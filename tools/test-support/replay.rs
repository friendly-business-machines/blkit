//! Instrument just the selected fixture before compiling generated Rust.
//! Production registrations stay immutable, including during recovery.
#[path = "task_hook.rs"]
mod task_hook;

pub fn guard(mut generated: String, task: &str) -> String {
    task_hook::prepend(
        &mut generated,
        task,
        r#"
    if REJECT_REPLAY.load(::std::sync::atomic::Ordering::SeqCst) {
        return ::std::result::Result::Err("committed task replayed".into());
    }
    "#,
    );
    generated.push_str("\npub static REJECT_REPLAY: ::std::sync::atomic::AtomicBool = ::std::sync::atomic::AtomicBool::new(false);\n");
    generated
}
