"use strict";
// U.N. Connect から、出来事と言葉を受け取る。取り決めの版は 1。
//
//   UNC.start({
//     lines: "chat:8,user:4,ai-synth:4",   受け取る言葉。「流れの名前:数」
//     onEvent(e) {},                       出来事が1つ起きた。同じ出来事は1度だけ
//     onLines(lines) {},                   いま残っている言葉。lines.chat など。0.25秒ごと
//     onStop(id) {},                       「いま止める」。id までの出来事を消す
//   });
//
// 視聴者の名前や言葉は、innerHTML ではなく textContent で入れてください。
const UNC = {
  // 見本を受け取っているか。
  sample: false,
  start(page) {
    const seen = new Set();
    let boot = null, after = null, stopped = 0;
    const poll = async () => {
      const query = new URLSearchParams({ after: after ?? "", lines: page.lines ?? "chat:8,user:4,ai-synth:4", ...page.query });
      // 本体が止まっている間は、次を待つ。返事の来ない取り寄せは、5秒であきらめる。
      const feed = await fetch(`${page.address ?? "feed"}?${query}`, { cache: "no-store", signal: AbortSignal.timeout(5000) })
        .then(res => res.ok ? res.json() : null)
        .catch(() => null);
      if (!feed) return;
      // 本体が始め直すと番号も始めから。直前の出来事だけを拾い直す。
      const restarted = boot !== null && boot !== feed.boot;
      boot = feed.boot;
      UNC.sample = feed.sample;
      page.onFeed?.(feed);
      if (restarted) { after = 0; stopped = feed.stopped; return; }
      if (feed.stopped > stopped && after !== null) page.onStop?.(feed.stopped);
      stopped = feed.stopped;
      after = feed.latest;
      for (const e of feed.events) {
        if (e.id <= stopped || (e.key && seen.has(e.key))) continue;
        if (e.key) seen.add(e.key);
        page.onEvent?.(e);
      }
      page.onLines?.(feed.lines);
    };
    (async function loop() {
      await poll().catch(reportError);
      setTimeout(loop, 250);
    })();
  },
};
