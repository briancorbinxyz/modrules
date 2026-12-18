# modrules (spike)

Module cycles and layer rules for a Rust crate, on fully resolved names, on stable Rust. A
demand-probe spike, not a product.

It runs `rust-analyzer scip` for the resolved uses and `rust-analyzer diagnostics` for what
rust-analyzer could not analyse, and prints both: the findings, then the blind spots, each with
file and line.

    RUST_ANALYZER=/path/to/rust-analyzer modrules [--rules layers.toml] [--package P] \
        [--target lib|'bin NAME'] [--tests] [--edges] [CRATE_DIR]
    modrules --tiers tiers.toml CRATE_DIR     # test tiers as a reachability rule

`fixtures/layered` is a crate with a known cycle, two layer breaks (one `#[cfg]`'d out) and a
`macro_rules!` body that hides an edge. `examples/proptastic-rs-tiers.toml` is the proptastic-rs
test-tiers rule as a tiers file.
