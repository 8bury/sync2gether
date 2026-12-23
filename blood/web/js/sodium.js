import createSodium from "./libsodium-sumo.js";

const sodium = await createSodium();
sodium._sodium_init();

const out = (at, size) => ({ at, size, out: true });
const into = (at, size) => ({ at, size, out: false });

export function cryptoImports(memory) {
  const call = (name, args) => {
    const held = [];
    const real = args.map((arg) => {
      if (typeof arg !== "object") return arg;
      const at = sodium._malloc(Math.max(arg.size, 1));
      if (!arg.out) sodium.HEAPU8.set(memory().subarray(arg.at >>> 0, (arg.at >>> 0) + arg.size), at);
      held.push({ ...arg, there: at });
      return at;
    });
    const status = sodium[`_${name}`](...real) | 0;
    for (const { at, size, out: back, there } of held) {
      if (back) memory().set(sodium.HEAPU8.subarray(there, there + size), at >>> 0);
      sodium.HEAPU8.fill(0, there, there + size);
      sodium._free(there);
    }
    return status;
  };
  const scalar = "crypto_core_ed25519_scalar_";
  const seal = "crypto_aead_chacha20poly1305_ietf_encrypt";
  const open = "crypto_aead_chacha20poly1305_ietf_decrypt";
  const extract = "crypto_kdf_hkdf_sha256_extract";
  const expand = "crypto_kdf_hkdf_sha256_expand";
  const setLength = (at, value) => {
    if (at) new DataView(memory().buffer).setBigUint64(at >>> 0, BigInt(value), true);
  };
  return {
    sodium_init: () => 0,
    sodium_memzero: (at, size) => { memory().fill(0, at >>> 0, (at >>> 0) + size); },
    randombytes_buf: (at, size) => {
      crypto.getRandomValues(memory().subarray(at >>> 0, (at >>> 0) + size));
    },
    [`${scalar}random`]: (r) => { call(`${scalar}random`, [out(r, 32)]); },
    [`${scalar}negate`]: (r, s) => { call(`${scalar}negate`, [out(r, 32), into(s, 32)]); },
    [`${scalar}reduce`]: (r, s) => { call(`${scalar}reduce`, [out(r, 32), into(s, 64)]); },
    crypto_core_ed25519_add: (r, p, q) => call("crypto_core_ed25519_add", [out(r, 32), into(p, 32), into(q, 32)]),
    crypto_scalarmult_ed25519_noclamp: (r, n, p) => (
      call("crypto_scalarmult_ed25519_noclamp", [out(r, 32), into(n, 32), into(p, 32)])
    ),
    crypto_scalarmult_ed25519_base_noclamp: (r, n) => (
      call("crypto_scalarmult_ed25519_base_noclamp", [out(r, 32), into(n, 32)])
    ),
    crypto_scalarmult_curve25519: (r, n, p) => (
      call("crypto_scalarmult_curve25519", [out(r, 32), into(n, 32), into(p, 32)])
    ),
    crypto_scalarmult_curve25519_base: (r, n) => (
      call("crypto_scalarmult_curve25519_base", [out(r, 32), into(n, 32)])
    ),
    crypto_hash_sha256: (r, data, size) => call("crypto_hash_sha256", [out(r, 32), into(data, size), BigInt(size)]),
    [extract]: (r, salt, saltSize, key, keySize) => (
      call(extract, [out(r, 32), into(salt, saltSize), saltSize, into(key, keySize), keySize])
    ),
    [expand]: (r, size, info, infoSize, key) => (
      call(expand, [out(r, size), size, into(info, infoSize), infoSize, into(key, 32)])
    ),
    [seal]: (r, length, plain, size, ad, adSize, _, nonce, key) => {
      setLength(length, size + 16);
      return call(seal, [
        out(r, size + 16), 0, into(plain, size), BigInt(size), into(ad, adSize), BigInt(adSize), 0,
        into(nonce, 12), into(key, 32),
      ]);
    },
    [open]: (r, length, _, sealed, size, ad, adSize, nonce, key) => {
      if (size < 16) return -1;
      setLength(length, size - 16);
      return call(open, [
        out(r, size - 16), 0, 0, into(sealed, size), BigInt(size), into(ad, adSize), BigInt(adSize),
        into(nonce, 12), into(key, 32),
      ]);
    },
  };
}
