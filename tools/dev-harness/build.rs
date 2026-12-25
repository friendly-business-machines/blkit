fn main() {
    for (source, output) in [
        ("examples/graph.bl", "graph.rs"),
        ("tests/fixtures/table_handoff.bl", "table_handoff.rs"),
    ] {
        println!("cargo:rerun-if-changed={source}");
        let source = std::fs::read_to_string(source).expect("read example graph");
        let generated = blkit_transpiler::transpile(&source).expect("compile example graph");
        let output =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"))
                .join(output);
        std::fs::write(output, generated).expect("write generated graph");
    }
}
