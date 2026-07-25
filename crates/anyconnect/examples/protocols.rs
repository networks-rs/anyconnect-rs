fn main() -> anyconnect::Result<()> {
    println!("OpenConnect {}", anyconnect::version());
    for protocol in anyconnect::supported_protocols()? {
        println!("{}: {}", protocol.name, protocol.description);
    }
    Ok(())
}
