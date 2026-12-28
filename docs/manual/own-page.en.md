# Making your own stream screen

[日本語](own-page.md)

Build the alerts, subtitles and effects yourself with HTML, CSS and JavaScript. The address in OBS stays `/obs`.

1. Under **Connections → OBS → Make your own**, press "Start from this look". The current look opens as files you can edit. "Start from scratch" gives you a very small page instead.
2. Edit the files with any tool. Keep "Preview" open: it repeats samples and follows every save.
3. Press "Put on stream". What OBS shows does not change until you do.

## Good to know

- In a page made with "Start from this look", colors and the position and size of subtitles are in `settings.js`. You can change them without CSS.
- The folder name is the page name, and you may rename it. `index.html` opens first.
- U.N. Connect never rewrites your page, not on updates and not when you change the look.
- "Your page shows" picks which of alerts, effects and subtitles your page handles. The ready-made look shows the rest, and your page does not receive it: without subtitles, `lines` is empty.
- "Back to the ready-made look" does not delete your page.
- Pages live in `stage-pages` next to the settings file. `stage-live` is the copy on stream; do not edit it.
- A page can hold up to 2000 files. Names starting with `.` and `node_modules` are left out.
- Sound comes out of OBS. In the preview, click the page once to hear it.
- Use your page in OBS on the same PC as U.N. Connect.

## Using a page someone gave you

A page cannot control U.N. Connect or read its settings. It does receive chat and subtitles, and could send them to another site. Use pages from people you trust.

## Receiving data

Load `unc.js` and call `UNC.start`.

```js
UNC.start({
  lines: "chat:8,user:4,ai-synth:4",
  onEvent(e) {},      // something happened; the same event comes only once
  onLines(lines) {},  // the words kept right now, about every 0.25 s
  onStop(id) {},      // "Stop now": remove events up to this id
});
```

Put names and messages from viewers in with `textContent`, not `innerHTML`.

### Event `e`

Missing fields are `undefined`. Use the fields rather than the sentence in `text`, and your page keeps working when the wording or language changes.

| Field | Meaning |
|---|---|
| `type` | `follow` `sub` `gift` `cheer` `raid` `reward` `clip` `effect` `other` |
| `who` `login` | Display name and login. Empty when `anonymous` is `true` |
| `amount` `unit` | A number and its unit: `bits`, `viewers`, `gifts` or `months` |
| `reward` | `id` and `title` of the reward |
| `message` | What the viewer wrote with it |
| `tier` | Subscription tier: `1000` `2000` `3000` |
| `label` `text` | Small heading and the finished sentence |
| `effect` | For `effect`: `confetti` `flash` `frame` |
| `clip` | For `clip`: the clip ID |
| `ms` | How long to show it, only when that is fixed |
| `id` `key` `at` | Number, mark of the same event, time |
| `cause` | Number of the original event. Words that came from the same event carry the same number |
| `test` | `true` for tests and samples |

Names and amounts are filled in for alerts from "Stream Event Notices". For alerts from your own wiring, put the same names into `facts` inside `meta`.

### Words `lines`

List the streams you want as `name:count` (up to 50 each). The newest words arrive, oldest first. `chat` is chat, `user` your voice, `ai-synth` the AI. Channels from your own wiring work too. Internal ones with `:` in the name do not.

| Field | Meaning |
|---|---|
| `id` | Number. Stays the same while a sentence is still being rewritten |
| `who` `text` | Speaker and words |
| `final` | Whether the sentence is finished |
| `age` | Milliseconds since it began |
| `at` | When it began |
| `cause` | Number of the original event |

If you send translations to another channel, match them with the original by `cause`; it works even when they arrive late or out of order.

### Without `unc.js`

Read `feed` in the same folder: `feed?after=<last latest>&lines=chat:8` returns `version`, `boot`, `latest`, `stopped`, `events` and `lines`. When `boot` changes, the engine restarted: read again from `after=0`. While `version` is 1, these fields keep their names and meaning.

## Older pages in `output`

Your own pages in `output` and `POST /output` work as before.
