import { readFileSync } from "fs"; import sodium from "libsodium-wrappers-sumo"; await sodium.ready; const L = sodium.libsodium;
const mod = new WebAssembly.Module(readFileSync(process.argv[2])); const names = WebAssembly.Module.imports(mod);
console.log("imports:", names.map(i => i.name).join(" ")); console.log("exports:", WebAssembly.Module.exports(mod).map(e => e.name).join(" "));
let x; const mem = () => new Uint8Array(x.memory.buffer);
// call a libsodium function: o = output pointer/length pairs, i = inputs
const call = (f, args) => { const tmp = []; const real = args.map(a => { if (typeof a !== "object") return a; const [p, n, out] = a; if (!p) return 0; const q = L._malloc(Math.max(n, 1)); L.HEAPU8.set(mem().subarray(p >>> 0, (p >>> 0) + n), q); tmp.push([p >>> 0, n, out, q]); return q; });
  const r = L["_" + f](...real); for (const [p, n, out, q] of tmp) { if (out) mem().set(L.HEAPU8.subarray(q, q + n), p); L._free(q); } return r | 0; };
const o = (p, n) => [p, n, true], i = (p, n) => [p, n, false];
const c = "crypto_"; const env = { sodium_init: () => 0, sodium_memzero: (p, n) => { mem().fill(0, p >>> 0, (p >>> 0) + n); }, randombytes_buf: (p, n) => { crypto.getRandomValues(mem().subarray(p >>> 0, (p >>> 0) + n)); },
  [c+"core_ed25519_scalar_random"]: r => call(c+"core_ed25519_scalar_random", [o(r,32)]), [c+"core_ed25519_scalar_negate"]: (r,s) => call(c+"core_ed25519_scalar_negate", [o(r,32),i(s,32)]),
  [c+"core_ed25519_scalar_reduce"]: (r,s) => call(c+"core_ed25519_scalar_reduce", [o(r,32),i(s,64)]), [c+"core_ed25519_add"]: (r,p,q) => call(c+"core_ed25519_add", [o(r,32),i(p,32),i(q,32)]),
  [c+"scalarmult_ed25519_noclamp"]: (q,n,p) => call(c+"scalarmult_ed25519_noclamp", [o(q,32),i(n,32),i(p,32)]), [c+"scalarmult_ed25519_base_noclamp"]: (q,n) => call(c+"scalarmult_ed25519_base_noclamp", [o(q,32),i(n,32)]),
  [c+"hash_sha256"]: (r,d,n) => call(c+"hash_sha256", [o(r,32),i(d,n),BigInt(n)]),
  [c+"kdf_hkdf_sha256_extract"]: (r,s,sn,k,kn) => call(c+"kdf_hkdf_sha256_extract", [o(r,32),i(s,sn),sn,i(k,kn),kn]), [c+"kdf_hkdf_sha256_expand"]: (r,rn,t,tn,k) => call(c+"kdf_hkdf_sha256_expand", [o(r,rn),rn,i(t,tn),tn,i(k,32)]),
  [c+"scalarmult_curve25519"]: (q,n,p) => call(c+"scalarmult_curve25519", [o(q,32),i(n,32),i(p,32)]), [c+"scalarmult_curve25519_base"]: (q,n) => call(c+"scalarmult_curve25519_base", [o(q,32),i(n,32)]),
  [c+"aead_chacha20poly1305_ietf_encrypt"]: (r,rl,m,mn,a,an,_,n,k) => call(c+"aead_chacha20poly1305_ietf_encrypt", [o(r,mn+16),0,i(m,mn),BigInt(mn),i(a,an),BigInt(an),0,i(n,12),i(k,32)]),
  [c+"aead_chacha20poly1305_ietf_decrypt"]: (r,rl,_,m,mn,a,an,n,k) => call(c+"aead_chacha20poly1305_ietf_decrypt", [o(r,mn-16),0,0,i(m,mn),BigInt(mn),i(a,an),BigInt(an),i(n,12),i(k,32)]) };
const missing = names.filter(n => !(n.name in env)).map(n => n.name); console.log("unhandled imports:", missing.join(" ") || "none"); console.log("missing in libsodium.js:", names.filter(n => n.name.startsWith(c) && !L["_" + n.name]).map(n => n.name).join(" ") || "none");
for (const n of missing) env[n] = () => { throw new Error("import " + n); };
x = new WebAssembly.Instance(mod, { env }).exports; x.__wasm_call_ctors?.(); x._initialize?.();
const put = s => { const b = new TextEncoder().encode(s); const p = x.blood_alloc(b.length, 16) >>> 0; mem().set(b, p); return [p, b.length]; };
console.log("handshake in wasm:", x.web_pake_check(...put("4821"), ...put("4821-gato-lua")));
