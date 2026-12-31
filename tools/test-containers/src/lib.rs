//! BLKit's disposable database and object storage fixtures.
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    env,
    fs::{self, File},
    net::Ipv4Addr,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use testcontainers_modules::testcontainers::{
    ContainerRequest, GenericImage, Image, TestcontainersError,
    bollard::errors::Error as DockerError,
    core::{IntoContainerPort, WaitFor, error::ClientError},
    runners::AsyncRunner,
};
pub use testcontainers_modules::testcontainers::{ImageExt, core::ExecCommand};
use testcontainers_modules::{postgres::Postgres, testcontainers::ContainerAsync};
use uuid::Uuid;

pub type DatabaseContainer = ContainerAsync<Postgres>;
pub type ObjectContainer = ContainerAsync<GenericImage>;

struct Owner {
    run: String,
    token: String,
    _lease: File,
}

fn uuid() -> String {
    Uuid::new_v4().simple().to_string()
}

// The OS releases this lock even on SIGKILL. A surviving test subprocess
// keeps its own lock if the outer Cargo supervisor dies first.
fn owner() -> &'static Owner {
    static OWNER: OnceLock<Owner> = OnceLock::new();
    OWNER.get_or_init(|| {
        assert_ne!(
            env::var("TESTCONTAINERS_COMMAND").as_deref(),
            Ok("keep"),
            "BLKit test containers require automatic removal"
        );
        let run = env::var("BLKIT_TEST_CONTAINER_RUN").unwrap_or_else(|_| uuid());
        assert!(run.len() == 32 && run.bytes().all(|b| b.is_ascii_hexdigit()));
        let token = uuid();
        let target = env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"));
        let folder = target.join(".blkit-containers");
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        dir.mode(0o700);
        dir.recursive(true)
            .create(&folder)
            .expect("create BLKit container registry");
        assert!(!folder.is_symlink(), "unsafe BLKit container registry");
        let pending = folder.join(format!(".{token}.tmp"));
        let mut options = File::options();
        #[cfg(unix)]
        options.mode(0o600);
        let lease = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&pending)
            .expect("create container owner record");
        lease.lock().expect("lock container owner record");
        let name = format!("{run}.{}.{token}", std::process::id());
        fs::rename(pending, folder.join(name)).expect("register container owner");
        Owner {
            run,
            token,
            _lease: lease,
        }
    })
}

fn bind_address() -> Ipv4Addr {
    if let Ok(ip) = env::var("BLKIT_TEST_BIND_IP") {
        return ip
            .parse()
            .expect("BLKIT_TEST_BIND_IP must be an IPv4 address");
    }
    // A devcontainer reaches its host through the bridge, outside loopback.
    match env::var("BLKIT_TESTCONTAINERS_HOST").as_deref() {
        Ok("host.docker.internal" | "host.containers.internal") => Ipv4Addr::UNSPECIFIED,
        _ => Ipv4Addr::LOCALHOST,
    }
}

// Podman's Docker API reports a name collision as 500 instead of 409.
fn occupied(status: u16, message: &str, slot: &str) -> bool {
    matches!(status, 409 | 500) && message.contains(slot) && message.contains("already in use")
}

#[test]
fn retry_only_collisions_for_the_requested_slot() {
    let slot = "blkit-test-v1-postgres-1";
    for status in [409, 500] {
        assert!(occupied(
            status,
            &format!("the container name /{slot} is already in use by ..."),
            slot
        ));
        assert!(!occupied(status, "another name is already in use", slot));
        assert!(!occupied(status, &format!("failed to create {slot}"), slot));
    }
}

async fn start<I: Image>(
    service: &str,
    port: u16,
    request: impl Fn() -> ContainerRequest<I>,
) -> ContainerAsync<I> {
    let owner = owner();
    let bind = bind_address();
    let deadline = Instant::now() + Duration::from_secs(180);
    // The engine reserves each name atomically, even across worktrees and
    // independent Cargo processes. A failed create never grants a third slot.
    loop {
        for slot in 1..=2 {
            let created = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let name = format!("blkit-test-v1-{service}-{slot}");
            let result = request()
                .with_container_name(&name)
                .with_label("org.blkit.test.project", "blkit")
                .with_label("org.blkit.test.service", service)
                .with_label("org.blkit.test.run", &owner.run)
                .with_label("org.blkit.test.owner", &owner.token)
                .with_label("org.blkit.test.pid", std::process::id().to_string())
                .with_label("org.blkit.test.created", created.to_string())
                .with_mapped_port(0, port.tcp())
                .with_host_config_modifier(move |host| {
                    host.publish_all_ports = Some(false);
                    let bindings = host.port_bindings.as_mut().expect("explicit test port");
                    for binding in bindings.values_mut().flatten().flatten() {
                        binding.host_ip = Some(bind.to_string());
                        binding.host_port = Some(String::new());
                    }
                })
                .start()
                .await;
            match result {
                Ok(container) => return container,
                Err(TestcontainersError::Client(ClientError::CreateContainer(
                    DockerError::DockerResponseServerError {
                        status_code,
                        message,
                    },
                ))) if occupied(status_code, &message, &name) => continue,
                Err(error) => panic!("starting BLKit {service}: {error:?}"),
            }
        }
        assert!(
            Instant::now() < deadline,
            "both BLKit {service} slots are busy; inspect just container-report"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

pub async fn postgres() -> DatabaseContainer {
    postgres_with(|request| request).await
}

pub async fn postgres_with(
    configure: impl Fn(ContainerRequest<Postgres>) -> ContainerRequest<Postgres>,
) -> DatabaseContainer {
    start("postgres", 5432, || {
        configure(Postgres::default().with_tag("17.6-alpine"))
    })
    .await
}

pub async fn seaweed() -> ObjectContainer {
    start("seaweedfs", 8333, || {
        GenericImage::new("chrislusf/seaweedfs", "4.48")
            .with_exposed_port(8333.tcp())
            .with_wait_for(WaitFor::message_on_stdout("S3 Endpoint:"))
            .with_env_var("AWS_ACCESS_KEY_ID", "admin")
            .with_env_var("AWS_SECRET_ACCESS_KEY", "secret")
            .with_env_var("S3_BUCKET", "my-bucket")
    })
    .await
}
