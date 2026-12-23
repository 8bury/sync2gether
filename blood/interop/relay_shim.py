import pathlib
import sys

tree = pathlib.Path(sys.argv[1])
shim = pathlib.Path(__file__).with_name("relay_shim.rs").read_text()


def swap(path, pairs):
    text = path.read_text()
    for old, new in pairs:
        if text.count(old) != 1:
            sys.exit(f"{path}: trecho não encontrado uma única vez: {old[:60]!r}")
        text = text.replace(old, new)
    path.write_text(text)


library = tree / "relay/src/lib.rs"
text = library.read_text()
start = text.index("    pub async fn serve(&self, listener: TcpListener) {")
end = text.index("    pub async fn serve_ws(")
library.write_text(
    text[:start]
    + "    pub async fn serve(&self, listener: TcpListener) {\n        tunnel(self.0.clone(), listener, false).await\n    }\n"
    + text[end:].split("#[cfg(test)]\nmod tests", 1)[0]
    + shim
)
swap(library, [
    ("        ws::serve(self.0.clone(), listener, config).await", "        *self.0.outside.config.lock().unwrap() = Some(config);\n        tunnel(self.0.clone(), listener, true).await"),
    ("    tls: Option<TlsAcceptor>,\n    state: Mutex<State>,", "    tls: Option<TlsAcceptor>,\n    outside: Outside,\n    state: Mutex<State>,"),
    ("            tls,\n            state:", "            tls,\n            outside: Outside::default(),\n            state:"),
])
swap(tree / "relay/src/tls.rs", [
    ("    Ok(TlsAcceptor::from(Arc::new(config)))", "    let acceptor = TlsAcceptor::from(Arc::new(config));\n    crate::remember(&acceptor, cert_pem, key_pem);\n    Ok(acceptor)"),
])
swap(tree / "relay/Cargo.toml", [('"signal"]', '"signal", "process"]')])
