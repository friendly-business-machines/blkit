# Development containers

## VS Code Dev Containers

In VS Code, run **Dev Containers: Reopen in Container** and choose the
configuration for your host:

- **blkit (Ubuntu 26.04 LTS)** — `.devcontainer/devcontainer.json`; for Fedora
  Silverblue with rootless Podman.
- **blkit (Windows + Docker Desktop)** —
  `.devcontainer/windows-docker-desktop/devcontainer.json`; for Windows VS Code
  with a Windows checkout and Docker Desktop's WSL 2 backend. Do not use this
  option from a VS Code Remote–WSL window.

Both configurations use `.devcontainer/Dockerfile`.

## Remote SSH devcontainer

The Docker Desktop and Podman Desktop Compose configurations run the same
`blkit-dev` development container and publish SSH on host port 2222. Run these
commands from the repository root in PowerShell.

### Shared SSH setup (all clients)

Before starting the container, create
`%USERPROFILE%\.ssh\devcontainer-authorized-keys`. It contains one OpenSSH
public-key entry per client, one entry per line. The private keys stay on their
respective clients and must never be copied into this file.

To create the file and add a public key supplied by any SSH client:

```powershell
$sshDir = Join-Path $env:USERPROFILE '.ssh'
$authorizedKeys = Join-Path $sshDir 'devcontainer-authorized-keys'
New-Item -ItemType Directory -Force $sshDir | Out-Null
if (-not (Test-Path $authorizedKeys)) {
    New-Item -ItemType File -Path $authorizedKeys | Out-Null
}
$publicKey = Read-Host 'Paste an OpenSSH public key'
Add-Content -LiteralPath $authorizedKeys -Value $publicKey -Encoding ascii
ssh-keygen -lf $authorizedKeys
```

The last command should list a fingerprint for each valid key. Add any additional
client's public key as another line. The Compose files mount this aggregate file
read-only; at startup, the container installs its entries as
`/home/dev/.ssh/authorized_keys`, owned by `dev:dev` with mode `0600`.
A missing or invalid file prevents startup. After changing the file, restart the
Compose service so it reloads the keys.

## Herdr

These instructions are only needed for Herdr clients.

### Desktop App

If you do not already have the default Windows OpenSSH key pair, create it:

<!-- markdownlint-disable MD013 -->
```powershell
if (-not (Test-Path "$HOME\.ssh\id_ed25519")) { ssh-keygen -t ed25519 -f "$HOME\.ssh\id_ed25519" }
```

Append its public key to the aggregate file once; this preserves other
clients' keys:

```powershell
Get-Content "$HOME\.ssh\id_ed25519.pub" | Add-Content "$HOME\.ssh\devcontainer-authorized-keys" -Encoding ascii
```
<!-- markdownlint-enable MD013 -->

The private key remains at `%USERPROFILE%\.ssh\id_ed25519`. That is a default
Windows OpenSSH identity, so no SSH config entry is needed. In Herdr Desktop,
connect to `ssh://dev@localhost:2222` (or `127.0.0.1:2222`).

### Mobile App

In Herdr, open **Add/Edit machine → Authentication → Private key → Generate
key**. The app displays the **Public key**; tap **Copy public key**, then append
that exact OpenSSH line to the aggregate file. Do not use **Copy authorized_keys
command**: container startup regenerates the server's `authorized_keys` file.
The Android private key stays on the phone. This example uses a placeholder;
replace it with the exact public-key line copied from Herdr:

<!-- markdownlint-disable MD013 -->
```powershell
Add-Content "$HOME\.ssh\devcontainer-authorized-keys" 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA... herdr-mobile@android'
```
<!-- markdownlint-enable MD013 -->

See Herdr's [Add a machine guide](https://github.com/tuan3w/herdr-mobile/blob/main/docs/GUIDE.md#3-add-a-machine).

**Phone connection:** connect Herdr on the phone to the Windows PC's LAN IP on
port `2222` (for example, `ssh://dev@192.168.1.20:2222`). The SSH port is
published on host interfaces, so Windows Firewall may need an inbound TCP 2222
rule limited to the **Private** profile and local subnet. Do not expose this
port publicly; this setup does not change Windows Firewall settings. From the
Windows PC itself, `localhost:2222` remains valid.

## Persistent server identity

Both remote Compose files mount the explicitly named `blkit-ssh-host-keys`
volume at `/var/lib/blkit/ssh-host-keys`, separate from `blkit-workspace` and SSH
configuration. Startup generates missing RSA, ECDSA, and Ed25519 host keys there
and reuses existing private keys. The directory is `root:root` mode `0700`, and
private keys are `root:root` mode `0600`. Invalid or inaccessible keys stop
startup; SSH does not fall back to keys in `/etc/ssh`. Password and
keyboard-interactive authentication remain disabled.

Rebuilding/recreating a container with the same volume preserves its SSH
fingerprints. **`compose down -v`, deleting this volume, or resetting the engine
can destroy the identity** (and `down -v` also deletes the workspace volume).
Docker and Podman use the same volume name, but their storage is independent;
switching engines does not transfer keys automatically. These volumes apply to
the remote Compose configurations, not the separate VS Code configurations.

### Preserve an existing running container's identity before upgrading

**Do this on the host before `compose up --build`, removing, or recreating the
old container.** An older running container keeps its keys in `/etc/ssh`; once
that container is removed, those keys may be unrecoverable. This migration
copies only its SSH host keys, never the host PC's own keys or all of `/etc/ssh`.
It does not stop/recreate the running container. Do not run concurrent migration
or Compose startup commands against the key volume.

Run the following in PowerShell. For Docker Desktop, use these values:

```powershell
$engine = 'docker'
$composeFile = '.devcontainer/compose.remote-docker-desktop.yaml'
```

For Podman Desktop, use these values instead; all remaining commands are the
same and must run against the engine containing the old running container:

```powershell
$engine = 'podman'
$composeFile = '.devcontainer/compose.remote-podman-desktop.yaml'
```

The script stops on engine failures, keeps a private host-side backup, uses an
isolated helper with no network, and **refuses a nonempty destination volume**.
If it refuses, do not clear or overwrite the volume: compare its fingerprints
with the old container and decide which identity to keep before proceeding.
The `blkit-dev` image must already exist in the selected engine.

```powershell
$ErrorActionPreference = 'Stop'
function Invoke-Engine {
    & $engine @args
    if ($LASTEXITCODE -ne 0) { throw "$engine $args failed" }
}
$oldContainer = 'blkit-remote-devcontainer'
$id = [guid]::NewGuid().ToString('N')
$helper = "blkit-ssh-key-migration-$id"
$backup = Join-Path $env:USERPROFILE ".ssh\blkit-host-key-backup-$id"
New-Item -ItemType Directory -Path $backup | Out-Null
# Restrict the backup directory BEFORE copying private keys into it.
$account = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
icacls $backup /inheritance:r /grant:r "${account}:(OI)(CI)F"
if ($LASTEXITCODE -ne 0) { throw 'Could not restrict the private-key backup' }
$before = @(Invoke-Engine exec -u root $oldContainer bash -ec '
  for type in rsa ecdsa ed25519; do
    ssh-keygen -lf /etc/ssh/ssh_host_${type}_key
  done
')
$before # Record these fingerprints through this trusted host/engine connection.
foreach ($type in 'rsa', 'ecdsa', 'ed25519') {
    foreach ($suffix in '', '.pub') {
        $source = "${oldContainer}:/etc/ssh/ssh_host_${type}_key${suffix}"
        Invoke-Engine cp $source $backup
    }
}
# Copy the shell script as a file to preserve quoting in Windows PowerShell too.
$importScript = @'
dir=/var/lib/blkit/ssh-host-keys
test -z "$(find "$dir" -mindepth 1 -maxdepth 1 -print -quit)" || {
  echo "Refusing to overwrite a nonempty host-key volume" >&2; exit 1;
}
install -d -o root -g root -m 700 "$dir"
for type in rsa ecdsa ed25519; do
  key=ssh_host_${type}_key
  # Cross-host copies may not preserve Unix ownership or private-key modes.
  chown root:root /tmp/imported-host-keys/$key
  chmod 600 /tmp/imported-host-keys/$key
  ssh-keygen -y -P "" -f /tmp/imported-host-keys/$key >/dev/null
  install -o root -g root -m 600 /tmp/imported-host-keys/$key "$dir/$key"
  install -o root -g root -m 644 /tmp/imported-host-keys/$key.pub "$dir/$key.pub"
done
'@
$scriptFile = Join-Path $backup 'import.sh'
[IO.File]::WriteAllText($scriptFile, $importScript.Replace("`r", ''),
    [Text.Encoding]::ASCII)
$mount = 'type=volume,source=blkit-ssh-host-keys,' + `
    'target=/var/lib/blkit/ssh-host-keys'
Invoke-Engine volume create blkit-ssh-host-keys
Invoke-Engine create --name $helper --user root --network none --mount $mount `
    --entrypoint sleep blkit-dev infinity
try {
    Invoke-Engine start $helper
    Invoke-Engine cp $backup "${helper}:/tmp/imported-host-keys"
    Invoke-Engine exec $helper bash -e /tmp/imported-host-keys/import.sh
    $after = @(Invoke-Engine exec $helper bash -ec '
      for type in rsa ecdsa ed25519; do
        ssh-keygen -lf /var/lib/blkit/ssh-host-keys/ssh_host_${type}_key
      done
    ')
    $after
    if (@(Compare-Object $before $after).Count -ne 0) {
        throw 'Fingerprint mismatch: do not recreate the old container'
    }
} finally {
    Invoke-Engine rm -f $helper
}
# Only after a successful comparison:
Invoke-Engine compose -f $composeFile up -d --build
```

Keep the backup private and outside the repository; it contains the server's
private identity. Retain it in protected storage or remove it after verifying
the recreated server. After recreation, read its fingerprints through the
trusted host/engine connection and compare them with the recorded originals:

```powershell
Invoke-Engine exec -u root blkit-remote-devcontainer bash -ec '
  for type in rsa ecdsa ed25519; do
    ssh-keygen -lf /var/lib/blkit/ssh-host-keys/ssh_host_${type}_key
  done
'
```

Existing clients should connect without a host-key mismatch. For a first-time
connection, compare the client's displayed fingerprint with this trusted output
before saving it. If the old keys are already lost and no backup exists, the
old identity cannot be recovered: an empty volume creates a new identity. Verify
its fingerprints independently through the trusted host/engine connection (not
just `ssh-keyscan` over the same network). Only then update the specific saved
host/port entry in each client's known-hosts store. Never blindly delete
`known_hosts` entries or accept an unexplained mismatch.

## Remote SSH: start and connect

If upgrading an existing container, complete the migration above first.
Choose the Compose engine in PowerShell.

Docker Desktop:

```powershell
docker compose -f .devcontainer/compose.remote-docker-desktop.yaml up -d --build
```

Podman Desktop:

```powershell
podman compose -f .devcontainer/compose.remote-podman-desktop.yaml up -d --build
```

Connect from the host with:

```powershell
ssh -p 2222 dev@localhost
```

Restart after changing authorized keys.

Docker Desktop:

```powershell
docker compose -f .devcontainer/compose.remote-docker-desktop.yaml restart
```

Podman Desktop:

```powershell
podman compose -f .devcontainer/compose.remote-podman-desktop.yaml restart
```
