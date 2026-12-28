"use strict";
// 配信に重ねる画面。使う設定は look(見た目)と files(自分の絵と音)。出来事は最後の page が受け取る。
const $ = id => document.getElementById(id);

const ICONS = {
  follow: '<path d="M12 20s-7.5-4.6-7.5-10A4.3 4.3 0 0 1 12 7.2 4.3 4.3 0 0 1 19.5 10c0 5.4-7.5 10-7.5 10z"/>',
  sub: '<path d="m12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.9-5.2-2.8-5.2 2.8 1-5.9L3.5 9.7l5.9-.8z"/>',
  gift: '<path d="M4 11h16v9H4zM3 7.5h18V11H3zM12 7.5V20M12 7.5c-5 0-5-4.5-2.5-4.5S12 7.5 12 7.5zm0 0c5 0 5-4.5 2.5-4.5S12 7.5 12 7.5z"/>',
  cheer: '<path d="M12 3 5 13l7 8 7-8zM5 13l7 2.5 7-2.5"/>',
  raid: '<circle cx="9" cy="8" r="3.2"/><path d="M3 19.5a6 6 0 0 1 12 0M15.2 5a3.2 3.2 0 0 1 0 6M17.4 14.2a6 6 0 0 1 3.6 5.3"/>',
  reward: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7v10M9 9.5 12 7l3 2.5"/>',
  other: '<path d="M18 9.5a6 6 0 1 0-12 0c0 5-2 6.5-2 6.5h16s-2-1.5-2-6.5M10 19.5a2 2 0 0 0 4 0"/>',
};
// [音の高さ, 始まる時(秒)]。大きな出来事ほど長い。
const CHIMES = {
  follow: [[659, 0], [988, .12]],
  sub: [[523, 0], [659, .1], [784, .2], [1047, .32]],
  gift: [[523, 0], [784, .1], [659, .2], [1047, .3], [1319, .42]],
  cheer: [[988, 0], [1319, .08], [1568, .16]],
  raid: [[392, 0], [523, .14], [659, .28], [784, .42], [1047, .6], [1319, .6]],
  reward: [[784, 0], [1047, .11]],
  other: [[659, 0], [784, .12]],
};

let queue = [], now = null, sound = null;

// ───── 音 ─────
let audio = null;
function quiet() {
  sound?.stop();
  sound = null;
}
function play(kind) {
  quiet();
  // 見本では、ページを1度押すまで鳴らさない。
  if (!look.volume || (UNC.sample && !navigator.userActivation?.hasBeenActive)) return;
  const own = files[`${kind}.sound`] ?? files["all.sound"];
  if (own) {
    const a = new Audio(own);
    a.volume = look.volume / 100;
    a.play().catch(() => {});
    sound = { stop: () => a.pause() };
    return;
  }
  audio ??= new AudioContext();
  const out = audio.createGain();
  out.gain.value = look.volume / 100 * .5;
  out.connect(audio.destination);
  for (const [hz, at] of CHIMES[kind]) for (const [times, share] of [[1, 1], [2, .28], [3.01, .1]]) {
    const o = audio.createOscillator(), g = audio.createGain(), t = audio.currentTime + .03 + at;
    o.frequency.value = hz * times;
    g.gain.setValueAtTime(0, t);
    g.gain.linearRampToValueAtTime(share * .5, t + .012);
    g.gain.exponentialRampToValueAtTime(.0004, t + 1.3 / times);
    o.connect(g).connect(out);
    o.start(t);
    o.stop(t + 1.4);
  }
  sound = { stop: () => out.disconnect() };
}

// ───── 紙吹雪と星 ─────
const sky = $("sky"), pen = sky.getContext("2d");
let bits = [], drawing = false, last = 0;
function scatter(kind, count) {
  const w = sky.width = innerWidth, h = sky.height = innerHeight;
  const colors = [look.accent, "#fffdf6", "#ff8fab", "#7bdff2", "#b8a1ff"];
  for (let i = 0; i < count; i++) {
    bits.push(kind === "star"
      ? { star: true, x: w * (.25 + Math.random() * .5), y: h * Math.random() * .6, vx: 0, vy: -h * .03, size: h * (.002 + Math.random() * .004), life: 1.5 + Math.random() * 2.5, wait: Math.random() * 1.2, color: i % 3 ? "#fffdf6" : look.accent }
      : { x: w * Math.random(), y: -h * Math.random() * .5, vx: (Math.random() - .5) * h * .16, vy: h * (.28 + Math.random() * .3), size: h * (.009 + Math.random() * .009), turn: Math.random() * 6, spin: (Math.random() - .5) * 9, life: 7, wait: 0, color: colors[i % colors.length] });
  }
  if (!drawing) { drawing = true; last = performance.now(); requestAnimationFrame(draw); }
}
function draw(t) {
  const dt = Math.min((t - last) / 1000, .1);
  last = t;
  pen.clearRect(0, 0, sky.width, sky.height);
  bits = bits.filter(b => b.life > 0 && b.y < sky.height + 40);
  for (const b of bits) {
    if ((b.wait -= dt) > 0) continue;
    b.x += b.vx * dt; b.y += b.vy * dt; b.life -= dt;
    pen.fillStyle = b.color;
    pen.globalAlpha = Math.min(1, b.life);
    if (b.star) {
      pen.beginPath(); pen.arc(b.x, b.y, b.size, 0, 7); pen.fill();
      continue;
    }
    b.turn += b.spin * dt;
    pen.save();
    pen.translate(b.x + Math.sin(b.turn) * b.size, b.y);
    pen.rotate(b.turn * .6);
    pen.scale(1, Math.cos(b.turn));
    pen.fillRect(-b.size / 2, -b.size * .8, b.size, b.size * 1.6);
    pen.restore();
  }
  pen.globalAlpha = 1;
  drawing = bits.length > 0;
  if (drawing) requestAnimationFrame(draw);
}

// ───── お知らせ ─────
const el = (tag, name, text) => {
  const e = document.createElement(tag);
  if (name) e.className = name;
  if (text !== undefined) e.textContent = text;
  return e;
};
function show(item) {
  const box = $("alert"), card = el("section", "card"), kind = ICONS[item.type] ? item.type : "other";
  box.className = `${look.style} ${look.place}`;
  // 字幕が上にある時は、その下に出す。
  const under = look.subtitles && look.place === "top" && look.lines_place.startsWith("top");
  box.style.paddingTop = under ? `${Math.max($("lines").getBoundingClientRect().bottom + innerHeight * .03, innerHeight * (.08 + .22 * look.lines_size / 100))}px` : "";
  const own = files[`${kind}.picture`] ?? files["all.picture"];
  let art;
  if (own) { art = el("img", "picture"); art.src = own; }
  else { art = el("div", "icon"); art.innerHTML = `<svg viewBox="0 0 24 24">${ICONS[kind]}</svg>`; }
  if (item.clip) {
    const url = new URL("https://clips.twitch.tv/embed");
    for (const [k, v] of [["clip", item.clip], ["autoplay", "true"], ["muted", "false"]]) url.searchParams.set(k, v);
    // Twitch は、埋め込んでいるページの名前をすべて求める。
    for (const host of new Set([location.hostname, ...[...(location.ancestorOrigins ?? [])].map(o => new URL(o).hostname)])) url.searchParams.append("parent", host);
    const clip = el("iframe");
    clip.src = url.href;
    clip.allow = "autoplay; fullscreen";
    card.append(clip);
  } else if (look.style === "moon") {
    const halo = el("div", own ? "halo photo" : "halo");
    halo.innerHTML = '<svg viewBox="0 0 100 100"><circle cx="50" cy="50" r="46"/></svg>';
    halo.append(art);
    card.append(halo);
  } else if (look.style !== "plain" || own) card.append(art);
  if (item.label) card.append(el("div", "kind", item.label));
  card.append(el("div", "text", item.text));
  if (look.style === "beam") card.append(el("i", "shine"));
  box.replaceChildren(card);
  const big = ["raid", "gift", "sub"].includes(kind);
  if (look.style === "party") scatter("paper", big ? 190 : 90);
  if (look.style === "moon") scatter("star", big ? 90 : 45);
  if (!item.clip) play(kind);
  now = { id: item.id, card, until: performance.now() + (item.ms ?? look.seconds * 1000), leaving: false };
}
function tick() {
  const t = performance.now();
  if (now && !now.leaving && t >= now.until) {
    now.leaving = true;
    now.until = t + 500;
    now.card.classList.add("leave");
  } else if (now?.leaving && t >= now.until) {
    $("alert").replaceChildren();
    now = null;
  }
  if (!now && queue.length) show(queue.shift());
}
function stop() {
  now = null;
  bits = [];
  quiet();
  $("alert").replaceChildren();
  $("frame").classList.remove("on");
}

// ───── 演出 ─────
let frameTimer = 0;
function effect(item) {
  if (item.effect === "flash") {
    $("flash").classList.remove("on");
    void $("flash").offsetWidth;
    $("flash").classList.add("on");
  } else if (item.effect === "frame") {
    $("frame").classList.add("on");
    clearTimeout(frameTimer);
    frameTimer = setTimeout(() => $("frame").classList.remove("on"), item.ms ?? 8000);
  } else scatter("paper", 220);
}

// ───── 字幕 ─────
function line(id, value) {
  const box = $(id), on = look.subtitles && value;
  box.classList.toggle("on", !!on);
  if (!on) return;
  box.style.setProperty("--accent", look[value.voice].color || look.accent);
  const who = look.names ? value.who : "";
  // 色を付ける名前が無ければ、言葉に付ける。
  box.classList.toggle("tinted", !who && !!(look[value.voice].color || !look.names));
  const key = `${who}\n${value.text}`;
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.replaceChildren(...(who ? [el("b", "", who)] : []), value.text);
}
// 見た目の設定を画面に当てる。
function dress() {
  const root = document.documentElement.style;
  root.setProperty("--accent", look.accent);
  root.setProperty("--size", look.lines_size / 100);
  root.setProperty("--back", look.lines_back / 100);
  $("lines").className = `${look.lines_place}${look.lines_back ? "" : " bare"}`;
}

// ───── 本体から受け取る ─────
const said = (lines, voice) => look[voice].show ? lines.map(l => ({ ...l, voice })) : [];
const newest = list => list.filter(l => l.age < 10000).sort((a, b) => a.id - b.id).at(-1);
const page = {
  lines: "chat:4,user:4,ai-synth:4",
  onEvent(e) {
    if (e.type === "effect") effect(e);
    else if (queue.length < 100) queue.push(e);
  },
  onLines(lines) {
    line("chat", newest(said(lines.chat, "chat")));
    line("talk", newest([...said(lines.user, "user"), ...said(lines["ai-synth"], "ai")]));
  },
  // この番号までの出来事を、すぐに消す。
  onStop(id) {
    queue = queue.filter(e => e.id > id);
    if (!now || now.id <= id) stop();
  },
};
setInterval(tick, 100);
