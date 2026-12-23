use std::io::{self, BufRead, Write};
use sync2gether_core::{protocol::{Control, Message}, secure};
fn send(b: &[u8]) { let mut o = io::stdout(); for x in b { write!(o, "{x:02x}").unwrap(); } writeln!(o).unwrap(); o.flush().unwrap(); }
fn recv() -> Vec<u8> { let mut s = String::new(); io::stdin().lock().read_line(&mut s).unwrap(); let s = s.trim(); assert!(!s.is_empty(), "rust: input ended");
  (0..s.len()/2).map(|i| u8::from_str_radix(&s[2*i..2*i+2],16).unwrap()).collect() }
fn main() {
  let a: Vec<String> = std::env::args().collect();
  let (p, m) = secure::pake_start("4821", &a[2]); send(&m);
  let key = secure::pake_finish(p, &recv()).unwrap();
  let (cipher, peer) = if a[1] == "host" {
    match secure::respond(&key, "rust", &recv()) { Ok(r) => { send(&r.answer); (r.cipher, r.peer) } Err(_) => { eprintln!("rust: rejected"); std::process::exit(3) } }
  } else { let (i, f) = secure::Initiator::start(&key, "rust").unwrap(); send(&f);
    match i.finish(&recv()) { Ok(x) => x, Err(_) => { eprintln!("rust: rejected"); std::process::exit(3) } } };
  for n in 0..3u64 { send(&cipher.seal(n, &Message::Request(Control::Seek(n as f64 + 0.25))).unwrap());
    eprintln!("rust <- {peer}: {:?}", cipher.open(n, &recv()).unwrap()); }
}
