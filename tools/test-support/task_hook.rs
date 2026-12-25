//! Run a test hook at entry to a generated task, before compiling the fixture.
pub fn prepend(generated: &mut String, task: &str, hook: &str) {
    let start = generated
        .find(&format!("pub fn {task}("))
        .expect("generated task");
    let body = start + generated[start..].find('{').expect("task body") + 1;
    generated.insert_str(body, hook);
}
