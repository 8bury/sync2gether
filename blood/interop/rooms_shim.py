import pathlib
import re
import sys

tree = pathlib.Path(sys.argv[1])
sides = sys.argv[2]
shim = pathlib.Path(__file__).with_name("rooms_shim.rs").read_text()


def body(path, signature, inner):
    text = path.read_text()
    at = text.index(signature)
    start = text.index(") {\n", at) + 4
    end = text.index("\n}\n", start)
    path.write_text(text[:start] + inner + text[end:])


network = tree / "src/network.rs"
rooms = tree / "src/network/rooms.rs"
relay = tree / "src/network/relay.rs"
if sides in ("host", "both"):
    body(network, "pub async fn host(", '    let _ = origin;\n    blood(vec!["direct".into(), "127.0.0.1:0".into(), key], None, Some(listener), events).await')
    body(rooms, "pub async fn host(", '    let _ = origin;\n    super::blood(vec!["approval".into(), "127.0.0.1:0".into(), "".into(), name], None, Some(listener), events).await')
    body(relay, "pub async fn host_with_tls(", '    let _ = origin;\n    super::blood(vec!["internet".into(), relay, "".into(), crate::discovery::local_name()], tls.1, None, events).await')
if sides in ("guest", "both"):
    body(network, "pub async fn guest(", '    let _ = origin;\n    blood(vec!["join".into(), addr.to_string(), key], None, None, events).await')
    body(rooms, "pub async fn guest(", '    let _ = origin;\n    super::blood(vec!["request".into(), address.to_string()], None, None, events).await')
    body(relay, "pub async fn guest_with_tls(", '    let _ = origin;\n    super::blood(vec!["code".into(), relay, code.to_string(), crate::discovery::local_name()], tls.1, None, events).await')
text = relay.read_text()
text = text.replace("pub struct ClientTls(Arc<rustls::ClientConfig>);", "pub struct ClientTls(Arc<rustls::ClientConfig>, Option<Vec<u8>>);")
text = text.replace("Self(default_tls_config())", "Self(default_tls_config(), None)")
text = text.replace("Ok(Self(Arc::new(config)))", "Ok(Self(Arc::new(config), None))")
text = text.replace("        Self::from_roots(roots)\n", "        Ok(Self(Self::from_roots(roots)?.0, Some(ca_pem.to_vec())))\n")
relay.write_text(text)
network.write_text(network.read_text().replace("#[cfg(test)]\nmod tests", shim + "\n#[cfg(test)]\nmod tests"))
manifest = tree / "Cargo.toml"
text = manifest.read_text()
line = next(l for l in text.splitlines() if re.match(r"tokio = ", l))
manifest.write_text(text.replace(line, line.replace("features = [", 'features = ["process", ', 1)))
for name in ("network", "rooms", "relay"):
    path = {"network": network, "rooms": rooms, "relay": relay}[name]
    path.write_text("#![allow(dead_code, unused_imports)]\n" + path.read_text())
