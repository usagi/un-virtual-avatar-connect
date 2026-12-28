"use strict";
// 出来事と言葉を出すだけの、いちばん小さなページです。ここから自由に作ってください。
const notice = document.getElementById("notice"), words = document.getElementById("words");
let timer = 0;

UNC.start({
  lines: "user:1,ai-synth:1",
  // e.type: follow / sub / gift / cheer / raid / reward / clip / effect / other
  // e.who(相手)、e.amount と e.unit(数)、e.reward.title(報酬名)、e.text(できあがった文)
  onEvent(e) {
    if (e.type === "effect") return;
    notice.textContent = e.text;
    notice.classList.add("on");
    clearTimeout(timer);
    timer = setTimeout(() => notice.classList.remove("on"), 5000);
  },
  onLines(lines) {
    const last = [...lines.user, ...lines["ai-synth"]].filter(l => l.age < 8000).sort((a, b) => a.id - b.id).at(-1);
    words.textContent = last ? last.text : "";
  },
  onStop() {
    notice.classList.remove("on");
  },
});
