# modrules

Module cycles and layer rules for a Rust crate, on fully resolved names, on stable Rust, with
the blind spots printed.

This is a spike: a prototype written to find out whether the idea works and whether anyone
wants it. It is not published on crates.io, its flags and output may change, and it has been
run on a handful of crates on one Linux host.

The prototype was written with an AI coding agent (Claude) and reviewed by Brian Corbin.

## What it does

It runs two rust-analyzer commands side by side:

- `rust-analyzer scip` for every resolved use. An edge is "module A uses an item defined in
  module B", including uses inside function bodies. Re-exports and glob imports land on the
  module that defines the item. Uses of modules themselves (`use crate::a::b` path segments,
  `mod x;`) are not edges, so a type and its own method can never make a cycle.
- `rust-analyzer diagnostics` for what rust-analyzer could not analyse: `#[cfg]` regions that
  are off, macro calls it could not expand, and names it could not resolve.

Then, for each library and binary target, it prints:

- every group of modules in a cycle (strongly connected components), with one shortest cycle
  and a file:line for each edge;
- the same again without parent/child edges (`mod.rs` uses a child, and the child uses
  `super::X`), because nearly every crate has those;
- each break of the rules file, with the uses behind it;
- the blind spots, counted, with file and line.

`#[cfg(test)]` code is left out by default; `--tests` puts it in.

## Running it

You need a stable toolchain with `rust-src`, and a rust-analyzer from 2026-11-23 or later. The
one in Rust 1.100.0's `rust-analyzer` component is older: its SCIP symbols don't name the crate
target, and modrules refuses its index with a message saying so. A release build from
[rust-analyzer's releases](https://github.com/rust-lang/rust-analyzer/releases) works; set
`RUST_ANALYZER` to it.

    rustup component add rust-src
    cargo build --release
    RUST_ANALYZER=/path/to/rust-analyzer \
        ./target/release/modrules --rules examples/fixture-layers.toml fixtures/layered

rust-analyzer's CLI subcommands carry no stability guarantee, so pin the version you use. This
was tried with rust-analyzer 2026-11-23 and 2026-12-07.

    modrules [--rules layers.toml] [--package P] [--target lib|'bin NAME'] [--tests]
             [--all-features] [--edges] [--show N] [--work DIR [--reuse]] [CRATE_DIR]
    modrules --tiers tiers.toml CRATE_DIR     # test tiers as a reachability rule

- `--all-features` turns every feature of every package on for the indexing run.
- `--edges` prints every module edge, one per line.
- `--show N` sets how many examples of each finding are printed (3 by default).
- `--work DIR --reuse` keeps rust-analyzer's output in DIR and reads it again next time.

It exits with 1 when a rule is broken. A run takes about 10 s on ripgrep and about a minute on
tokio, almost all of it rust-analyzer loading the workspace.

### The rules file

Layers are listed outermost first. A module may use its own layer and the ones below it. A layer
may hold several modules side by side. `forbid` pairs name modules or outside paths:

```toml
layers = ["crate::app", ["crate::infra", "crate::adapters"], "crate::domain"]

[[forbid]]
from = "crate::domain"
to = "std::process"
```

`examples/` has layer files for ripgrep's `rg`, cargo-modules and tokio. They were written from
each crate's module names, not by its authors. `examples/proptastic-rs-tiers.toml` is one
repository's test-tiers rule as a tiers file.

### Output, on the fixture

`fixtures/layered` is a crate whose answers are known: one cycle, a layer break through a call
in a function body, one behind `#[cfg(feature = "fast")]`, and one hidden in a `macro_rules!`
body.

```
== layered (lib): 9 modules, 10 module edges from 20 uses, 3 uses of other crates
cycles: 1 groups of modules [2]; between non-nested modules: 1 groups [2]
  [1] 2 modules, not through a parent/child edge: crate::domain::order, crate::domain::pricing
      crate::domain::order -> crate::domain::pricing   src/domain/order.rs:1 uses price (2 uses)
      crate::domain::pricing -> crate::domain::order   src/domain/pricing.rs:2 uses Order (3 uses)
rule breaks: 2
  crate::domain::order -> crate::infra::cache: layer crate::domain may not use layer crate::infra, which is above it
      src/domain/order.rs:22 uses warm, in cfg'd-out code
  crate::domain::order -> crate::infra::db: layer crate::domain may not use layer crate::infra, which is above it
      src/domain/order.rs:11 uses write
blind spots, what this run could not see:
  1 #[cfg]'d-out regions not analysed (default features, this host's target; --all-features turns every feature on)
      off because feature = "fast" is disabled: 1 at src/domain/order.rs:19
    1 uses inside them were resolved by path alone and are counted, marked cfg'd-out
  0 macro calls not expanded
  0 names, methods or types rust-analyzer could not resolve
  1 macro_rules! bodies name paths; their 1 calls make uses this run cannot see: connect_db! at src/domain/order.rs:16
  ...
```

## Known blind spots

The tool prints each of these per crate, counted, with locations. None of them is silent.

- **`#[cfg]` code that is off.** A run sees one feature set (the default, or all features with
  `--all-features`) on the host's target. Code for other operating systems, `loom`, `miri` and
  the like is not analysed. rust-analyzer still resolves plain paths there; those uses are
  counted and marked "in cfg'd-out code", but method calls there are not resolved.
- **Uses inside `macro_rules!` bodies.** rust-analyzer resolves nothing inside a macro body, so a
  macro whose body calls `crate::infra::x()` hides that edge at every call. The tool lists each
  such body, and each call with the macro's name.
- **Macro calls rust-analyzer could not expand**, and names it could not resolve.
- **`#[path]` modules.** A file that is a module of several crates is indexed for one of them.
- **`include!`s of other files.**

And some limits that are not counted:

- **With `--all-features`, code that is off only when a feature is on**
  (`#[cfg(not(feature = …))]`) is not listed: the diagnostics run takes no feature settings.
- **Calls through a trait** point at the trait, never at an impl. The report gives their number.
- **Edges go to where an item is defined, not to the path used.** That is right for layers, and
  wrong for a rule like "only use `infra` through its facade".
- **Outside paths in rules** match a definition's path segments in order, with private modules
  allowed between (`std::net::TcpStream` matches `std::net::tcp::TcpStream`). That can
  over-match.

## Tests

    cargo test
    RUST_ANALYZER=/path/to/rust-analyzer cargo test -- --ignored

The ignored tests run rust-analyzer on the fixture.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT license](LICENSE-MIT), at your option.
