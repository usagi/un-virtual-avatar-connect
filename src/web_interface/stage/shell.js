"use strict";
// OBS に貼る1枚。用意した見た目を出し、自作のページがあれば、任された所をそちらに出させる。
let look = null, files = {}, ownAddress = "", parts = [];
const preview = location.pathname.endsWith("/preview");
const draft = new URLSearchParams(location.search).get("page");
document.body.classList.toggle("preview", preview);

function showOwn(own) {
  parts = own?.parts ?? [];
  const place = own?.draft ? `draft/${encodeURIComponent(own.draft)}` : "live";
  // 自作のページは別の名前で開く。U.N. Connect の操作はできない。
  const address = own ? `http://stage.localhost:${location.port || 80}/own/${place}/?${own.revision}` : "";
  if (address === ownAddress) return;
  ownAddress = address;
  const frame = document.createElement("iframe");
  frame.allow = "autoplay; fullscreen";
  frame.setAttribute("sandbox", "allow-scripts allow-same-origin allow-forms allow-presentation");
  frame.src = address;
  $("own").replaceChildren(...(own ? [frame] : []));
}

UNC.start({
  lines: page.lines,
  address: "/obs/feed",
  get query() {
    return {
      ...(preview && { sample: 1 }),
      ...(preview && draft && { page: draft }),
      ...("obsstudio" in window && { obs: 1, size: `${innerWidth}x${innerHeight}` }),
    };
  },
  onFeed(feed) {
    ({ look, files } = feed);
    dress();
    showOwn(feed.own);
  },
  onEvent(e) {
    if (!parts.includes(e.type === "effect" ? "effects" : "alerts")) page.onEvent(e);
  },
  onLines(lines) {
    page.onLines(parts.includes("subtitles") ? { chat: [], user: [], "ai-synth": [] } : lines);
  },
  onStop: page.onStop,
});
