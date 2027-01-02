{
const $ = (id) => document.getElementById(id);
const color = (name) => getComputedStyle(probe[name]).color;
// Canvas needs real colours, and light-dark() only resolves on an element.
const probe = {};
for (const name of ["--ink", "--dim", "--line", "--blue", "--mark", "--tint", "--bg"]) {
  probe[name] = document.createElement("i");
  probe[name].style.cssText = `color:var(${name});display:none`;
  document.body.append(probe[name]);
}
const NAMES = { schrader: "Schrader tyre", eg53ma4: "Schrader EG53MA4 tyre", gm: "GM tyre", toyota: "Toyota tyre", tx141w: "LaCrosse TX141W", acurite: "Acurite Tower", wh24: "Fine Offset WH24", wh65b: "Fine Offset WH65B", wh25: "Fine Offset WH25", wh31e: "Ambient Weather WH31E" };
// Where rtl_433 reads half the messages, from bench/README.md.
const RTL_HALF = { simulated: 4.9, offcentre: 7.3, toyota: 8.3, acurite: 3.3, wh31e: 7.1, gm: 4.7 };
const DECODER_RATE = 250000;
const get = async (url) => { const r = await fetch(url); if (!r.ok) throw new Error(r.status); return r.arrayBuffer(); };
const wasm = get("halfbit.wasm");

let original, iq, rate = DECODER_RATE, clip, packets = [], bursts = [], items = [], chosen = -1, view = "values", win = [0, 1], levels, workers = [], run = 0, picture;

// ---- decoding, spread over background workers ----

function decode() {
  const mine = ++run, started = performance.now();
  workers.forEach((w) => w.terminate());
  workers = [];
  packets = []; bursts = []; items = []; chosen = -1;
  const jobs = [], seconds = iq.length / 2 / rate;
  const cores = Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 4) - 1));
  // Cut by time, so that every core has work. Each piece sees a little of its neighbours, and
  // reports only the packets that start inside it.
  const before = 0.06, after = 0.12, at = (t) => Math.max(0, Math.min(iq.length, Math.round(t * rate) * 2));
  if (rate === DECODER_RATE) {
    const piece = Math.max(0.26, Math.min(4, seconds / cores / 2));
    for (let t = 0; t < seconds; t += piece) jobs.push({ from: Math.max(0, t - before), keep: [t, t + piece], a: at(t - before), b: at(t + piece + after) });
  }
  for (let t = 0; t < seconds; t += 10.5) jobs.push({ bursts: true, from: t, a: at(t), b: at(t + 11) });
  let next = 0, done = 0, failed = "";
  const say = () => {
    const left = jobs.length - done, took = ((performance.now() - started) / 1000).toFixed(1);
    $("status").textContent = failed || (left ? `Decoding: ${Math.round((100 * done) / jobs.length)}%…` : `${count(packets.length, "packet")} decoded in ${took} s. ${seconds.toFixed(seconds < 10 ? 2 : 0)} s of signal, ten sensor types.` + (rate === DECODER_RATE ? "" : " The decoder needs 250000 samples/s, so only the modulation is shown."));
  };
  const size = Math.min(jobs.length, cores);
  for (let i = 0; i < size; i++) {
    const w = new Worker("worker.js");
    const give = () => {
      if (next >= jobs.length) return w.terminate();
      const j = jobs[next], id = next++;
      w.postMessage({ id, bursts: j.bursts, rate, iq: iq.slice(j.a, j.b) });
    };
    w.onmessage = ({ data }) => {
      if (mine !== run) return;
      if (data.ready) return give();
      if (data.error) failed = "The decoder stopped: " + data.error;
      const j = jobs[data.id];
      if (data.found) { j.bursts ? addBursts(data.found, j.from) : addPackets(data.found, j); done++; refresh(); }
      say(); give();
    };
    w.onerror = (e) => { failed = "The decoder could not start: " + (e.message || "blocked by this browser"); say(); };
    wasm.then((code) => w.postMessage({ wasm: code }), () => { failed = "The decoder could not be loaded."; say(); });
    workers.push(w);
  }
  say(); refresh(); levels = null; drawMap(true);
}

const length = (p) => ((p.header + p.bits.length * p.per_bit) * p.chip) / rate;
function addPackets(found, { from, keep }) {
  // One sensor can latch on to another's packet, so where they overlap the cleanest stays.
  const mine = found.map((p) => ({ ...p, time: p.time + from })).filter((p) => p.time >= keep[0] && p.time < keep[1]);
  const all = packets.concat(mine).sort((a, b) => b.quality - a.quality);
  packets = [];
  for (const p of all) if (!packets.some((q) => p.time < q.time + length(q) && q.time < p.time + length(p))) packets.push(p);
}
function addBursts(found, from) {
  for (const b of found) {
    const x = { ...b, start: b.start + from, end: b.end + from };
    if (!bursts.some((o) => x.start < o.end && o.start < x.end)) bursts.push(x);
  }
}
function refresh() {
  const was = items[chosen];
  const free = bursts.filter((b) => b.modulation !== "Unknown" && !packets.some((p) => b.start < p.time + length(p) && p.time < b.end));
  items = packets.map((p) => ({ at: p.time, to: p.time + length(p), p })).concat(free.map((b) => ({ at: b.start, to: b.end, b }))).sort((x, y) => x.at - y.at);
  const same = was ? items.findIndex((i) => Math.abs(i.at - was.at) < 1e-3) : -1;
  const best = items.reduce((m, i, n) => (i.p && (m < 0 || i.p.quality > items[m].p.quality) ? n : m), -1);
  chosen = same >= 0 && (touched || items[same].p) ? same : best >= 0 ? best : items.length ? 0 : -1;
  heard(); drawMap(); show();
}

// ---- what was heard ----

const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const node = (tag, text, parent) => { const e = document.createElement(tag); if (text !== undefined) e.textContent = text; if (parent) parent.append(e); return e; };
const short = (text) => text.replace(/ \(.*/, "");
function heard() {
  const box = $("heard");
  box.replaceChildren();
  const groups = new Map();
  items.forEach((i, n) => {
    if (!i.p) return;
    const id = i.p.fields.find((f) => f.name === "ID")?.text ?? "", key = i.p.sensor + id;
    if (!groups.has(key)) groups.set(key, { sensor: i.p.sensor, id, n: 0 });
    Object.assign(groups.get(key), { last: n, n: groups.get(key).n + 1 });
  });
  if (!groups.size) return;
  node("h2", "Sensors heard", box);
  const t = node("table", undefined, Object.assign(node("div", undefined, box), { className: "scroll" }));
  const values = [...new Set([...groups.values()].flatMap((g) => readings(items[g.last].p).map((f) => f.name)))];
  const head = node("tr", undefined, node("thead", undefined, t));
  ["Sensor", "ID", ...values, "Packets"].forEach((h) => node("th", h, head));
  const body = node("tbody", undefined, t);
  for (const g of groups.values()) {
    const r = node("tr", undefined, body), p = items[g.last].p;
    r.dataset.i = g.last;
    node("td", NAMES[g.sensor], r); node("td", g.id, r);
    values.forEach((v) => node("td", short(p.fields.find((f) => f.name === v)?.text ?? ""), r));
    node("td", g.n, r);
    r.onclick = () => pick(g.last);
  }
}
const readings = (p) => p.fields.filter((f) => !["ID", "Flags", "CRC", "Checksum"].includes(f.name));

// ---- drawing ----

function surface(canvas) {
  const w = canvas.clientWidth, h = canvas.clientHeight, k = devicePixelRatio || 1;
  canvas.width = w * k; canvas.height = h * k;
  const g = canvas.getContext("2d");
  g.scale(k, k); g.font = '12px "DejaVu Sans",Verdana,system-ui,sans-serif';
  return [g, w, h];
}
const VIRIDIS = [[68, 1, 84], [72, 40, 120], [62, 74, 137], [49, 104, 142], [38, 130, 142], [31, 158, 137], [53, 183, 121], [110, 206, 88], [181, 222, 43], [253, 231, 37]];
const shade = Array.from({ length: 256 }, (_, i) => { const t = (i / 255) * 9, k = Math.min(8, t | 0); return VIRIDIS[k].map((v, c) => v + (VIRIDIS[k + 1][c] - v) * (t - k)); });
// A shorter window shows single bits when zoomed in, a longer one separates frequencies.
const N = 256, hanns = Object.fromEntries([32, 256].map((l) => [l, Float64Array.from({ length: N }, (_, i) => { const k = i - (N - l) / 2; return k < 0 || k >= l ? 0 : (0.5 - 0.5 * Math.cos((2 * Math.PI * k) / l)) * Math.sqrt(N / l); })]));
const flip = Uint16Array.from({ length: N }, (_, i) => parseInt(i.toString(2).padStart(8, "0").split("").reverse().join(""), 2));
function spectrum(at, out, hann) {
  const re = new Float64Array(N), im = new Float64Array(N);
  for (let i = 0; i < N; i++) { const s = 2 * (at + i); re[flip[i]] = ((iq[s] ?? 127.5) - 127.5) * hann[i]; im[flip[i]] = ((iq[s + 1] ?? 127.5) - 127.5) * hann[i]; }
  for (let size = 2; size <= N; size *= 2) for (let k = 0; k < size / 2; k++) {
    const c = Math.cos((2 * Math.PI * k) / size), s = -Math.sin((2 * Math.PI * k) / size);
    for (let a = k; a < N; a += size) { const b = a + size / 2, x = re[b] * c - im[b] * s, y = re[b] * s + im[b] * c; re[b] = re[a] - x; im[b] = im[a] - y; re[a] += x; im[a] += y; }
  }
  for (let i = 0; i < N; i++) out[i] += re[i] * re[i] + im[i] * im[i];
}
const M = { left: 46, right: 4, top: 20, bottom: 24 };
const nice = (span, want) => { const raw = span / want, p = 10 ** Math.floor(Math.log10(raw)); return [1, 2, 5, 10].map((m) => m * p).find((s) => s >= raw); };
function ticks(g, span, step, unit, w, y, start = 0) {
  for (let n = Math.ceil(start / step - 1e-9); n * step <= start + span + 1e-9; n++) {
    const text = +(n * step).toFixed(4) + ((n + 1) * step > start + span + 1e-9 ? unit : ""), half = g.measureText(text).width / 2;
    g.fillText(text, Math.min(w - half - 1, M.left + ((n * step - start) / span) * (w - M.left - M.right)), y);
  }
}
const total = () => iq.length / 2 / rate;
function drawMap(fresh) {
  if ($("map").clientWidth < 100) return; // not laid out yet
  const [g, w, h] = surface($("map")), pw = w - M.left - M.right, ph = h - M.top - M.bottom, [t0, t1] = win, seconds = t1 - t0, cols = Math.round(pw);
  if (fresh || !picture || picture.width !== cols) {
    const db = new Float32Array(cols * N), one = new Float64Array(N), step = (seconds * rate) / cols, hann = hanns[seconds < 0.06 ? 32 : 256], looks = Math.max(1, Math.min(moving ? 1 : 6, Math.round(step / N) + 1));
    for (let c = 0; c < cols; c++) { one.fill(0); for (let l = 0; l < looks; l++) spectrum(Math.round(t0 * rate + (c + l / looks) * step) - (step < N ? N / 2 : 0), one, hann); for (let i = 0; i < N; i++) db[c * N + i] = 10 * Math.log10(one[i] / looks + 1e-3); }
    // Colours are set by the whole recording and stay put while zooming.
    if (!levels) { const v = Float32Array.from({ length: 4000 }, (_, i) => db[Math.floor((i * 7919.37) % db.length)]).sort(); levels = [v[1200], Math.max(v[1200] + 18, v[3992])]; }
    const [lo, hi] = levels;
    picture = document.createElement("canvas"); picture.width = cols; picture.height = N;
    const pg = picture.getContext("2d"), img = pg.createImageData(cols, N), px = new Uint32Array(img.data.buffer);
    for (let c = 0; c < cols; c++) for (let i = 0; i < N; i++) { const q = shade[Math.max(0, Math.min(255, ((db[c * N + ((i + N / 2) % N)] - lo) / (hi - lo)) * 255)) | 0]; px[(N - 1 - i) * cols + c] = (255 << 24) | (q[2] << 16) | (q[1] << 8) | q[0]; }
    pg.putImageData(img, 0, 0);
  }
  g.imageSmoothingEnabled = false; g.drawImage(picture, M.left, M.top, pw, ph);
  g.fillStyle = color("--ink"); g.textBaseline = "middle"; g.textAlign = "right";
  const fs = nice(rate / 1000, 6);
  for (let f = -Math.floor(rate / 2000 / fs) * fs; f <= rate / 2000; f += fs) { const y = M.top + ph * (0.5 - (f * 1000) / rate); if (y > M.top - 1 && y < M.top + ph + 1) g.fillText((f > 0 ? "+" : "") + f, M.left - 6, y); }
  g.textAlign = "left"; g.fillText("kHz from centre", 0, 7);
  g.textAlign = "center"; g.textBaseline = "top";
  ticks(g, seconds, nice(seconds, w < 500 ? 4 : 8), " s", w, h - M.bottom + 7, t0);
  const x = (t) => M.left + ((t - t0) / seconds) * pw;
  g.save(); g.beginPath(); g.rect(M.left, 0, pw, h); g.clip();
  items.forEach((i, n) => {
    if (i.to < t0 || i.at > t1) return;
    const a = x(i.at), b = Math.max(a + 3, x(i.to));
    g.fillStyle = n === chosen ? color("--mark") : i.p ? color("--ink") : color("--dim");
    g.fillRect(a, M.top - 6, b - a, 4);
    if (n === chosen) { g.strokeStyle = "#fff"; g.lineWidth = 1.5; g.strokeRect(a - 2, M.top + 1, b - a + 4, ph - 2); }
  });
  g.restore();
  const all = total(), zoomed = seconds < all * 0.999;
  if (zoomed) { g.fillStyle = color("--line"); g.fillRect(M.left, h - 4, pw, 3); g.fillStyle = color("--ink"); g.fillRect(M.left + (t0 / all) * pw, h - 4, Math.max(4, (seconds / all) * pw), 3); }
  $("out").disabled = $("all").disabled = !zoomed; $("in").disabled = seconds <= SHORTEST * 1.001;
  $("map").style.cursor = zoomed ? "grab" : "pointer";
}

// ---- zoom ----

const SHORTEST = 0.01;
let moving = false, waiting = 0, settle = 0;
function look(from, span) {
  const all = total(), s = Math.max(Math.min(SHORTEST, all), Math.min(all, span)), a = Math.max(0, Math.min(all - s, from));
  win = [a, a + s];
  moving = true;
  if (!waiting) waiting = requestAnimationFrame(() => { waiting = 0; drawMap(true); });
  clearTimeout(settle); settle = setTimeout(() => { moving = false; drawMap(true); }, 140);
}
const zoomAt = (t, by) => { const s = win[1] - win[0], n = Math.max(SHORTEST, Math.min(total(), s * by)); look(t - ((t - win[0]) / s) * n, n); };
const middle = () => { const i = items[chosen], m = i && (i.at + i.to) / 2; return i && m > win[0] && m < win[1] ? m : (win[0] + win[1]) / 2; };
const timeAt = (x) => { const r = $("map").getBoundingClientRect(); return win[0] + Math.max(0, Math.min(1, (x - r.left - M.left) / (r.width - M.left - M.right))) * (win[1] - win[0]); };

const mix = (from, to, hz) => { const re = new Float64Array(to - from), im = new Float64Array(to - from); for (let i = from; i < to; i++) { const a = (-2 * Math.PI * hz * (i - from)) / rate, c = Math.cos(a), s = Math.sin(a), I = (iq[2 * i] ?? 127.5) - 127.5, Q = (iq[2 * i + 1] ?? 127.5) - 127.5; re[i - from] = I * c - Q * s; im[i - from] = I * s + Q * c; } return [re, im]; };
function averaged(from, to, hz, n) {
  const half = n >> 1, [re, im] = mix(from - half, to + half + 1, hz), out = new Float32Array(to - from);
  let r = 0, q = 0;
  for (let i = 0; i < re.length; i++) { r += re[i]; q += im[i]; if (i >= n) { r -= re[i - n]; q -= im[i - n]; } if (i >= 2 * half && i - 2 * half < out.length) out[i - 2 * half] = Math.hypot(r, q) / n / 127.5; }
  return out;
}
function trace(g, y, x0, pw, toY, stroke, width) {
  g.strokeStyle = stroke; g.lineWidth = width; g.beginPath();
  const per = y.length / pw;
  if (per > 2) for (let c = 0; c < pw; c++) { let lo = 1e9, hi = -1e9; for (let i = Math.floor(c * per); i < (c + 1) * per && i < y.length; i++) { lo = Math.min(lo, y[i]); hi = Math.max(hi, y[i]); } g.lineTo(x0 + c, toY(lo)); g.lineTo(x0 + c, toY(hi)); }
  else y.forEach((v, i) => g.lineTo(x0 + i / per, toY(v)));
  g.stroke();
}
function show() {
  if ($("map").clientWidth < 100) return;
  const i = items[chosen], has = !!i;
  for (const id of ["zoom", "raw", "tuned"]) $(id).hidden = !has, $(id).style.display = has ? "" : "none";
  $("detail").replaceChildren();
  if (!has) { $("what").textContent = "Nothing found yet"; return; }
  const p = i.p, where = `signal ${chosen + 1} of ${items.length}, at ${i.at.toFixed(3)} s`;
  $("what").textContent = p ? `${NAMES[p.sensor]}: ${where}` : `Unknown sensor: ${where}`;
  $("whole").style.display = $("values").style.display = p ? "" : "none";
  $("whole").setAttribute("aria-pressed", view === "whole"); $("values").setAttribute("aria-pressed", view === "values");
  let from, to, bit, first = 0, last = 0, wanted = [];
  if (p) {
    bit = p.chip * p.per_bit;
    const data = p.time * rate + p.header * p.chip;
    wanted = view === "values" ? p.fields.slice(p.fields.findIndex((f) => f.name === "ID") + 1) : p.fields;
    first = view === "values" ? wanted[0].from : 0; last = view === "values" ? wanted.at(-1).from + wanted.at(-1).len : p.bits.length;
    from = (view === "values" ? data + first * bit : p.time * rate) - bit; to = data + last * bit + bit;
    i.data = data;
  } else { const pad = (i.to - i.at) * 0.03; from = (i.at - pad) * rate; to = Math.min((i.to + pad) * rate, from + 0.12 * rate); }
  from = Math.max(0, Math.round(from)); to = Math.min(iq.length / 2, Math.round(to));
  const X = (s, pw) => M.left + ((s - from) / (to - from)) * pw;
  const axes = (g, w, h, top, max, label, min = 0) => {
    const ph = h - top - 22, Y = (v) => top + ph * (1 - (v - min) / (max - min));
    g.strokeStyle = color("--line"); g.lineWidth = 1; g.strokeRect(M.left + 0.5, top + 0.5, w - M.left - M.right - 1, ph);
    g.fillStyle = color("--ink"); g.textAlign = "right"; g.textBaseline = "middle";
    const s = nice(max - min, 4); for (let v = Math.ceil(min / s) * s; v <= max; v += s) g.fillText(+v.toFixed(4), M.left - 5, Y(v));
    const ms = ((to - from) / rate) * 1e3, st = nice(ms, w < 500 ? 4 : 8); g.textAlign = "center"; g.textBaseline = "top";
    ticks(g, ms, st, " ms", w, h - 16);
    g.textAlign = "left"; g.textBaseline = "alphabetic"; g.fillText(label, M.left, 13);
    return Y;
  };
  {
    const [g, w, h] = surface($("raw")), pw = w - M.left - M.right, y = new Float32Array(to - from);
    for (let s = from; s < to; s++) y[s - from] = Math.hypot(iq[2 * s] - 127.5, iq[2 * s + 1] - 127.5) / 127.5;
    const Y = axes(g, w, h, 20, Math.max(0.02, y.reduce((a, b) => Math.max(a, b), 0)) * 1.08, "Received, all frequencies (1 = full scale)");
    trace(g, y, M.left, pw, Y, color("--ink"), 0.8);
  }
  const [g, w, h] = surface($("tuned")), pw = w - M.left - M.right;
  const chip = p ? p.chip : Math.max(3, (i.b.short * rate) / 2e6), n = Math.max(1, Math.round(chip));
  const two = (p ? p.deviation : i.b.keying === "FSK" ? i.b.deviation : 0), f = p ? p.freq : i.b.freq;
  let y = averaged(from, to, f + two, n);
  if (two) { const low = averaged(from, to, f - two, n); y = y.map((v, k) => v - low[k]); }
  const peak = y.reduce((a, b) => Math.max(a, Math.abs(b)), 0.005), Y = axes(g, w, h, 20, peak * (p ? 1.75 : 1.1), two ? "Tuned: upper tone minus lower tone" : p ? "Tuned, averaged over one half-bit" : "Tuned to this signal", two ? -peak * 1.1 : 0);
  if (p) {
    const top = 20, tall = h - 42, px = (bit / (to - from)) * pw;
    for (let b = first; b <= last; b++) { const edge = wanted.some((q) => q.from === b || q.from + q.len === b); if (edge || px > 5) { g.strokeStyle = color(edge ? "--dim" : "--line"); g.lineWidth = edge ? 1 : 0.5; g.beginPath(); const xx = X(i.data + b * bit, pw); g.moveTo(xx, top); g.lineTo(xx, top + tall); g.stroke(); } }
    g.fillStyle = color("--ink"); g.textAlign = "center"; g.textBaseline = "middle";
    if (px >= 8) for (let b = first; b < last; b++) g.fillText(p.bits[b], X(i.data + (b + 0.5) * bit, pw), top + 30);
    for (const q of wanted) { const mid = X(i.data + (q.from + q.len / 2) * bit, pw), room = q.len * px - 6, t = [short(q.text), q.name].find((s) => g.measureText(s).width < room); if (t) g.fillText(t, mid, top + 12); }
  }
  trace(g, y, M.left, pw, Y, color("--blue"), 1.3);

  const box = $("detail");
  if (p) {
    node("p", p.fields.map((q) => `${q.name} ${q.text}`).join(",  "), box);
    const c = node("p", undefined, box); c.className = "dim"; node("code", p.hex, c);
    c.append(`  Frequency ${(p.freq / 1e3).toFixed(1)} kHz from centre. ${Math.round(p.quality * 100)}% of the energy is where the bits say it should be.`);
  } else {
    const b = i.b;
    node("p", `${b.keying === "FSK" ? "Two tones" : "On/off keying"}, ${b.modulation.toUpperCase().replace("MANCHESTER", "Manchester")}. Short ${b.short.toFixed(0)} µs${b.code === "MC_ZEROBIT" ? "" : `, long ${b.long.toFixed(0)} µs`}. Frequency ${(b.freq / 1e3).toFixed(1)} kHz from centre.`, box);
    if (b.bits.length > 7) { node("p", `First message, ${b.bits.length} bits:`, box); node("code", b.bits.slice(0, 400), box); }
    const line = `rtl_433 -X 'n=name,m=${b.keying}_${b.code},s=${b.short.toFixed(0)},l=${b.code === "MC_ZEROBIT" ? 0 : b.long.toFixed(0)},r=${b.reset.toFixed(0)}'`;
    node("p", "To decode it with rtl_433:", box); const r = Object.assign(node("div", undefined, box), { className: "row" }); node("code", line, r);
    const copy = node("button", "Copy", r); copy.onclick = () => navigator.clipboard.writeText(line).then(() => (copy.textContent = "Copied"), () => (copy.textContent = "Select and copy"));
  }
}

// ---- controls ----

let touched = false;
const pick = (n) => { if (!items.length) return; touched = true; chosen = (n + items.length) % items.length; const i = items[chosen], s = win[1] - win[0]; if (i.at < win[0] || i.to > win[1]) look((i.at + i.to - s) / 2, s); else drawMap(); show(); };
function load(data, sampleRate) { original = data.slice(0, data.length & ~1); rate = sampleRate; iq = original; win = [0, total()]; touched = false; $("noise").value = 0; $("noise").disabled = original.length / 2 / rate > 20; level(); decode(); }
let wanted = 0;
async function example(id) {
  const mine = ++wanted, e = EXAMPLES.find((x) => x.id === id);
  $("about").textContent = e.about + " ";
  if (e.file) { const a = node("a", "Recording", $("about")); a.href = SOURCE + e.file; $("status").textContent = "Loading the recording…"; }
  try {
    const data = e.file ? new Uint8Array(await get(FILES + e.file)) : simulatedCar();
    if (mine !== wanted) return;
    clip = e; $("rate").value = DECODER_RATE; load(data, DECODER_RATE);
  } catch { if (mine === wanted) $("status").textContent = "The recording could not be loaded from GitHub. Check your connection, or open a file of your own."; }
}
function strongest() {
  // Carrier power while on, from 40 us averages.
  const n = 10, v = [];
  for (let s = 0; s + 2 * n < original.length; s += 2 * n) { let e = 0; for (let k = 0; k < 2 * n; k++) e += (original[s + k] - 127.5) ** 2; v.push(e / n); }
  return Float64Array.from(v).sort()[Math.floor(v.length * 0.985)];
}
function addNoise(db) {
  const power = strongest(), sigma = Math.sqrt((power * 10 ** (-db / 10)) / 2), scale = Math.min(1, 110 / (Math.sqrt(power) + 2.6 * sigma));
  const out = new Uint8Array(original.length); let seed = 12345;
  const unit = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) + 1) / 4294967297;
  for (let k = 0; k < out.length; k += 2) { const r = Math.sqrt(-2 * Math.log(unit())) * sigma, a = 2 * Math.PI * unit(); out[k] = Math.max(0, Math.min(255, Math.round((original[k] - 127.5 + r * Math.cos(a)) * scale + 127.5))); out[k + 1] = Math.max(0, Math.min(255, Math.round((original[k + 1] - 127.5 + r * Math.sin(a)) * scale + 127.5))); }
  return out;
}
function level() {
  const n = +$("noise").value, db = 20 - n, half = clip && RTL_HALF[clip.id];
  $("level").textContent = !n ? ($("noise").disabled ? "Only for recordings up to 20 s" : "None") : `Strongest signal ${db === 0 ? "as strong as" : Math.abs(db) + " dB " + (db > 0 ? "above" : "below")} the added noise.` + (half ? ` In the benchmark, rtl_433 needs ${half} dB to read half of this sensor's messages.` : "");
}
EXAMPLES.forEach((c) => { const o = node("option", c.name, $("clip")); o.value = c.id; });
$("clip").onchange = () => example($("clip").value);
// Everything here works on unsigned bytes. Other formats are scaled to fill them.
function toBytes(buffer, kind) {
  if (kind === "cs8") return Uint8Array.from(new Uint8Array(buffer), (v) => v ^ 128);
  const v = kind === "cs16" ? new Int16Array(buffer, 0, buffer.byteLength >> 1) : kind === "cf32" ? new Float32Array(buffer, 0, buffer.byteLength >> 2) : null;
  if (!v) return new Uint8Array(buffer);
  let peak = 1e-9; for (const s of v) if (Math.abs(s) > peak && Number.isFinite(s)) peak = Math.abs(s);
  return Uint8Array.from(v, (s) => Math.round((s / peak) * 127 + 127.5) || 0);
}
function open(file) {
  if (!file) return;
  wanted++;
  if (file.size > 3.2e8) return void ($("status").textContent = "That file is over 320 MB. Cut a shorter piece first.");
  const kind = file.name.split(".").pop().toLowerCase(), named = file.name.match(/[_-](\d+(?:\.\d+)?)([kM])(?=[_.\-])(?!.*[_-]\d+(?:\.\d+)?[kM](?=[_.\-]))/);
  if (named && named[1] * (named[2] === "k" ? 1e3 : 1e6) >= 1000 && !/M$/.test(named[2])) $("rate").value = named[1] * 1e3;
  file.arrayBuffer().then((b) => { clip = null; $("clip").value = ""; $("about").textContent = file.name; load(toBytes(b, kind), Math.max(1000, +$("rate").value || DECODER_RATE)); });
}
$("file").onchange = (e) => open(e.target.files[0]);
addEventListener("dragover", (e) => { e.preventDefault(); document.body.classList.add("over"); });
addEventListener("dragleave", () => document.body.classList.remove("over"));
addEventListener("drop", (e) => { e.preventDefault(); document.body.classList.remove("over"); open(e.dataTransfer.files[0]); });
$("noise").oninput = level;
$("noise").onchange = () => { const n = +$("noise").value; iq = n ? addNoise(20 - n) : original; touched = false; decode(); };
$("rate").onchange = () => { if (!clip) { rate = Math.max(1000, +$("rate").value || DECODER_RATE); decode(); } };
$("whole").onclick = () => { view = "whole"; show(); };
$("values").onclick = () => { view = "values"; show(); };
$("prev").onclick = () => pick(chosen - 1);
$("next").onclick = () => pick(chosen + 1);
$("in").onclick = () => zoomAt(middle(), 0.5);
$("out").onclick = () => zoomAt(middle(), 2);
$("all").onclick = () => look(0, total());
const fingers = new Map();
let moved = 0;
$("map").onpointerdown = (e) => { if (e.button) return; fingers.set(e.pointerId, e.clientX); if (fingers.size === 1) moved = 0; else moved = 99; $("map").setPointerCapture(e.pointerId); };
$("map").onpointermove = (e) => {
  if (!fingers.has(e.pointerId)) return;
  const before = [...fingers.values()], dx = e.clientX - fingers.get(e.pointerId);
  const wide = $("map").clientWidth - M.left - M.right, s = win[1] - win[0];
  if (fingers.size === 2) {
    const middleTime = timeAt((before[0] + before[1]) / 2);
    fingers.set(e.pointerId, e.clientX);
    const now = [...fingers.values()];
    zoomAt(middleTime, Math.max(20, Math.abs(before[0] - before[1])) / Math.max(20, Math.abs(now[0] - now[1])));
    return;
  }
  moved += Math.abs(dx); fingers.set(e.pointerId, e.clientX);
  if (moved > 6 && s < total()) look(win[0] - (dx / wide) * s, s);
};
$("map").onpointerup = (e) => {
  if (!fingers.delete(e.pointerId) || moved > 6) return;
  const t = timeAt(e.clientX); let m = -1;
  const away = (i) => Math.max(i.at - t, t - i.to, 0);
  items.forEach((i, n) => { if (m < 0 || away(i) < away(items[m])) m = n; });
  if (m >= 0) pick(m);
};
$("map").onpointercancel = (e) => fingers.delete(e.pointerId);
$("map").addEventListener("wheel", (e) => {
  const s = win[1] - win[0];
  if (e.ctrlKey || e.metaKey) { e.preventDefault(); zoomAt(timeAt(e.clientX), Math.exp(Math.max(-60, Math.min(60, e.deltaY)) * 0.01)); }
  else if (Math.abs(e.deltaX) > Math.abs(e.deltaY) && s < total()) { e.preventDefault(); look(win[0] + (e.deltaX / $("map").clientWidth) * s, s); }
}, { passive: false });
$("map").onkeydown = (e) => {
  const act = { ArrowLeft: () => pick(chosen - 1), ArrowRight: () => pick(chosen + 1), "+": $("in").onclick, "=": $("in").onclick, "-": $("out").onclick, 0: $("all").onclick }[e.key];
  if (act && !e.ctrlKey && !e.metaKey) { e.preventDefault(); act(); }
};
let wide = innerWidth;
addEventListener("resize", () => { if (innerWidth !== wide) { wide = innerWidth; drawMap(); show(); } });
new MutationObserver(() => { drawMap(); show(); }).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => { drawMap(); show(); });
example(EXAMPLES[0].id);
}
