// Runs the Rust decoder. Each message is one job: a stretch of samples and what to look for.
let rust;
const text = (packed) => {
  const at = Number(packed >> 32n), length = Number(packed & 0xffffffffn);
  const out = new TextDecoder().decode(new Uint8Array(rust.memory.buffer, at, length));
  rust.release(at, length);
  return JSON.parse(out);
};
onmessage = async ({ data: job }) => {
  try {
    if (job.wasm) {
      rust = (await WebAssembly.instantiate(job.wasm)).instance.exports;
      return postMessage({ ready: true });
    }
    const at = rust.reserve(job.iq.length);
    new Uint8Array(rust.memory.buffer).set(job.iq, at);
    const found = job.bursts ? text(rust.bursts(at, job.iq.length, job.rate)) : text(rust.packets(at, job.iq.length));
    rust.release(at, job.iq.length);
    postMessage({ id: job.id, found });
  } catch (e) {
    postMessage({ id: job.id, error: String(e), found: [] });
  }
};
