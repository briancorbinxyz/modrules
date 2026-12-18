//! Dumps a SCIP index: documents, then occurrences of one file.
use protobuf::Message;
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1])?;
    let index = scip::types::Index::parse_from_bytes(&bytes)?;
    println!("tool {:?} root {}", index.metadata.tool_info.name, index.metadata.project_root);
    for doc in &index.documents {
        if args.len() > 2 && doc.relative_path.contains(&args[2]) {
            println!("== {} occ {} sym {}", doc.relative_path, doc.occurrences.len(), doc.symbols.len());
            for info in &doc.symbols {
                for rel in &info.relationships {
                    println!("rel {} -> {} impl={} ref={} def={}", info.symbol, rel.symbol, rel.is_implementation, rel.is_reference, rel.is_definition);
                }
            }
            for occ in &doc.occurrences {
                println!("{:?} roles={} enc={:?} {}", occ.range, occ.symbol_roles, occ.enclosing_range, occ.symbol);
            }
        } else if args.len() == 2 {
            println!("{} occ {}", doc.relative_path, doc.occurrences.len());
        }
    }
    Ok(())
}
