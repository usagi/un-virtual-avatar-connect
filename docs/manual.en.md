# U.N. Connect User Manual

[日本語](manual.ja.md) · [README](../README.md)

## Quick start in 3 steps

1. **Open**: Extract the whole Windows ZIP and open `un-connect.exe`. If you installed it with UNPM, just open it.
2. **Choose what you want**: Pick one, such as reading chat aloud, and press the gold button. The wiring is prepared for you.
3. **Connect**: Sign in to Twitch in **Connections**, then add the address for subtitles and alerts to OBS.

**Before updating** — Close the app and back up your settings. To go back, restore the previous version and its matching settings.

When in doubt, look for the **gold button**. Only the next step you need is gold.

**Upgrading from an older version** — Update both sender and receiver to versions that support UNLink. Keeping your settings does not make a Zenoh-only app compatible. Connect to apps on the same PC. Existing flow identifiers such as unmfz still work. Do not rename them.

## Screens

### Live

Before a stream, pick a setup and press "Start with this setup". While you are live, lines show what happened and what it led to; select a line to see each step, from arrival to the last word. After the stream, this page shows how it went and lets you tidy up.

![Example stream showing the steps from an AI question to speech](images/manual-live.png)

“AIに質問” (Ask the AI) is an example Channel Points reward. Your stream shows the reward names you set in Twitch.

With U.N. Avatar running on the same PC, **Portraits** shows the avatars and their names. The pictures update when outfits change. Select **Symbols** to show the broadcaster and any enabled AI co-host from the settings Connect has loaded. A solo broadcaster gets one symbol. If you see “No cast information”, start the engine and check **Connections**. Select **Portraits** to switch back.

Use the try buttons at the bottom to test rewards and speech before you stream. Subtitles, voice and avatar really move.

### Setups

Keep the title, scene, apps and more for each kind of stream. Pick one to set them all. "Tidy up" puts things back when you are done.

![Setups](images/manual-setups.png)

### Connections

Status and settings for Twitch, AI, speech, OBS, U.N. Avatar and others. A triangle marks the one to check now.

![Connections](images/manual-connections.png)

### Look back

After a stream, see on one page what happened and how your avatar and voice replied, with the times of the lively moments.

![Look back](images/manual-recap.png)

## FAQ

### Q1. Nothing happens when someone chats
Check that the broadcaster is signed in under **Connections → Twitch**. Then see whether a star appears on the chat line in **Live**. If it does but you hear nothing, check the speech connection.

### Q2. Subtitles or alerts do not appear in OBS
Paste the address from **Connections → OBS** into a Browser source in OBS, and set its width and height to your canvas size. The page says "Showing in OBS" once it is connected. It works only while U.N. Connect is running. If everything appears small in a corner, the source still has the OBS default size (800 × 600).

### Q3. Can I use it without AI?
Yes. Reading chat, alerts, rewards and avatar control need no AI contract or API key. Only if you want to talk with an AI, sign in to ChatGPT or enter an API key under **Connections → AI**. An AI running on your own computer works too ([Talking to an AI on your own server](#talking-to-an-ai-on-your-own-server)). To speak to it, pick your microphone under **Connections → Microphone**.

<details>
<summary>Details (features, wiring, keyboard, files, updates)</summary>

### Requirements
- Windows 10 or 11 (64-bit)
- Nothing else to install. Only UNPackageManager, opened by the update check in the settings, may report a missing VCRUNTIME140.dll; it then needs the [Visual C++ Redistributable (x64)](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) from Microsoft.

### Features
See, try and add mechanisms. Whatever you add also appears in the wiring.

### Wiring (Flowgraph Studio)
Edit a mechanism directly as boxes and lines. The engine checks it before saving and keeps the previous version.

- The card with a star is what starts it. Follow the thick, glowing line from left to right to see the order. Thin lines carry values.
- Lines go around other cards.
- Fixed values are written inside the card that uses them. Select the card and change them on the right. A "log" mark shows where something, such as a failure, is written to the log.
- A card shows only the pins in use. Select it to see the rest. Drag a line over a card and the pins it fits will open.
- **Show all** at the bottom left shows every node, including values and logs, and every pin.
- If cards overlap, the wiring is laid out again on screen. The file changes only when you move a card or press "Layout", and then save.
- Press the name of the wiring at the top left. Below the list you can **make new wiring, copy it, or remove it**. New wiring does not run until you save it. You can bring removed wiring back under "Go back".
- Once you save a copy, both the original and the copy run. If they wait for the same thing, change one of them first.
- A dashed line leads to a node in another wiring. Select the node and press "Open that wiring" to go there.

See the [node catalogue](manual/node-catalog.md) (Japanese).

### Talking to the AI
Press "Talk to the AI" under **Connections → Microphone**. The listening model for the language of the window (about 40 MB) is downloaded once. Your voice is turned into text on this PC; that text is sent to the AI service you chose, or to your own server. See [voice input](manual/tutorials/voice-input.md) (Japanese) for help, other languages and Whisper, which uses your GPU when it can and the CPU otherwise.

### Using your ChatGPT plan
If you have a ChatGPT plan, you can talk with the AI on that plan without creating an API key.

1. Under **Connections → AI**, choose "OpenAI" and "ChatGPT plan", then press "Continue with ChatGPT".
2. Sign in with the browser that opens, and allow use of your plan.
3. Choose a model, press "Save", then "Restart now".

- The allowance is shared with ChatGPT itself and other apps. "View usage" opens the page that shows what is left.
- When you reach the limit, the window says so and the AI stays silent until the allowance returns. It never switches to an API key and charges you on its own.
- Only conversations use the plan, not speech recognition, image creation or the "AI Analyze" node.
- Some accounts and contracts do not allow using the plan in apps.
- The sign-in is kept on this PC in `%APPDATA%\virtual-avatar-connect\chatgpt-login.json`. Treat it like a key and do not share it. "Sign out" removes it.

### Talking to an AI on your own server
You can use an OpenAI-compatible server you run yourself, such as llama.cpp, Ollama or LM Studio. Conversations go only to that server, and keys for other AI services are never sent to it.

1. Start your server.
2. Under **Connections → AI**, choose "Your own server", enter its address (for example `http://127.0.0.1:8080/v1`) and press "Load the model list".
3. Choose a model, press "Save", then "Restart now".

- If the server needs a key, copy it and press "Paste an API key". The environment variable `VAC_OWN_SERVER_API_KEY` works too.
- When you change the address, the key for the old server is no longer used. Enter the key again.
- The server must offer the OpenAI Responses API (`/v1/responses`).
- How fast it replies depends on the model and the computer. The first reply after the server has been idle takes longer, because the model has to load. If replies are slow, choose a smaller model.
- A model that cannot read images is not sent pictures of your screen. It is only told that there was one.
- The "AI Analyze" node in the wiring cannot use your own server yet.

### Fixing how a word is read
In **Live**, select the line of something that was read aloud and press "Fix a reading". For chat and AI replies, you can pick the word from the text that was read.

Without a line to select, press `Ctrl+K`, find "Fix how a word is read", and enter the word and how it should sound. Either way it works from the next line spoken, even while you stream. Select a word you changed to go back to the reading before. See [the reading dictionary](manual/tutorials/dictionary-editor-and-quick-add.md) (Japanese).

### Getting ready to stream in one press
Under **Setups**, decide the title, category, tags, OBS scene, mode, apps to open or close, flows that work and rewards to show for each kind of stream. "Use this setup" changes only what differs from now, and you see what will change before you press it.

- Anything left empty stays as it is. "Copy what is set now" fills a setup from Twitch and OBS.
- If you are live, viewers see the change right away. It never starts the stream.
- For each app, choose open, close or leave as is. Closing only asks the app to close and never forces it. If it asks whether to save, answer in that app.
- **Tidy up** puts back what the setup changed: it closes the apps the setup opened, brings back resting flows and hidden rewards, and returns to the mode you had before. Apps that were already open stay open. It is not available while you stream or record.
- Modes made in earlier versions appear in the list as setups.
- To switch OBS scenes, turn on "Enable WebSocket server" under Tools → WebSocket Server Settings in OBS. The port and password are read from the OBS settings on this PC. OBS in portable mode is not supported.

### Making channel point rewards
**Setups → Make and change rewards** creates a reward on Twitch with a name, points and a description. You can also change the price, pause it, and hide or show it. The first time, sign in to Twitch once more to allow this. Twitch does not let this app change rewards that were made on Twitch itself.

### Looking back on a stream
When you stream or record with OBS, or go live on Twitch, a record is kept under **Look back** by itself until you stop. You can also open it during the stream.

- "Lively moments" are where chat picked up, or where raids, gift subs and the like came in. The times start a little earlier so you can see why. If you recorded, the time inside the recording is shown too.
- Press "Mark this moment" under **Live** while streaming to keep that time as well.
- "Copy the times" copies a list to use when editing. "Find the video and clips" opens the video on Twitch at that time and lists the clips that were made.
- Records stay on this PC only, up to 100 streams. The names of people who followed or redeemed rewards are kept, but the text of chat messages and who wrote them are not. You can delete each record, or turn this off.
- To notice streaming and recording in OBS, turn on "Enable WebSocket server" under Tools → WebSocket Server Settings in OBS.

### Alerts and effects in OBS
One address under **Connections → OBS** shows subtitles, alerts and effects on a transparent background.

- **Test**: Shows a follow, a raid and so on in OBS only. Nothing goes to chat or the AI.
- **Look**: Pick one of four styles, then the color, position, time and sound. Changes apply at once. "See a sample" plays it in your browser, even without OBS.
- **Subtitles**: Pick one of six positions, the size and how dark the backing is. Chat, your voice and the AI can each have their own color, or be hidden. The small picture changes as you choose. Lines without a name take the color themselves. For your own color, type a code such as `#ff8fab`.
- **Real events**: Add "Stream Event Notices" under **Features**. Alerts that overlap are shown one after another.
- **Your own pictures and sounds**: Press "Use my pictures and sounds" and put files such as `raid.gif`, `follow.png` or `all.mp3` in the folder. Names are `follow`, `sub`, `gift`, `cheer`, `raid`, `reward`, `other` for anything else, and `all` for every alert. Pictures: png, gif, webp, jpg, svg. Sounds: mp3, wav, ogg.
- **While you stream**: Throw confetti, flash the screen, show the glowing frame, repeat the last alert, or stop now. `Ctrl+K` finds these too.

If you cannot hear alerts on stream, check "Control audio via OBS" on the Browser source and the audio mixer. For separate pages, see [OBS browser sources](manual/obs-browser-sources.md) (Japanese).

### Making the screen yourself
Under **Connections → OBS → Make your own**, "Start from this look" opens the current look as HTML, CSS and JavaScript you can edit. "Preview" follows every save. Your stream changes only when you press "Put on stream". Updates of U.N. Connect never change your page. You can also make only the alerts and leave subtitles to the ready-made look. See [Making your own stream screen](manual/own-page.en.md) for everything a page can receive.

### Going back to earlier contents
**Settings → Go back** lists what your wiring and settings used to be, newest first. Press "Go back to this" to return to one. What you had before is kept too, so you can change your mind. Mechanisms you deleted can also be brought back. Settings take effect after a restart.

### Records for when something goes wrong
**Settings → Records → What happened** keeps setup changes, apps that were opened or closed, and connections that stopped working, with the time. They stay after you close the window. They hold no conversation or keys, so you can save them with "Save to file" and attach them when you ask for help. "Details" can contain what was said in chat.

### Control from other web pages
Only pages on this PC and OBS can control U.N. Connect. To use your own page on another site, add its address to `web_ui_allowed_origins` in the [configuration](manual/conf-reference.md) (Japanese).

### Keyboard
- `Ctrl+K`: find a feature
- `Ctrl+F`: search the list on screen (nodes in the wiring, the log, the reading dictionary); elsewhere, find a feature
- `Ctrl+S`: press the Save button on screen, even while you are typing
- `Ctrl+Z`, `Ctrl+Y` (`Ctrl+Shift+Z`): undo and redo, for the text in a field or for the wiring
- `Tab`, `Enter`: move to the next control, press it

### Files (Windows)
- Settings and profiles: `%APPDATA%\UN Virtual Avatar Connect\`

U.N. Virtual Avatar Connect up to 2.1 uses the same place, so your settings carry over.

### Using earlier settings
If you used 2.x on this PC, your settings already appear under **Settings → Profiles**. Bring in settings from another folder or PC here.

1. Press **Choose a file** and pick a `conf.toml` or an exported ZIP. "Use my earlier settings" on the first screen also leads here.
2. The wiring, dictionaries and other files it uses are copied from the same folder. The originals are not changed.
3. Press **Switch to this** in the list, then restart.

- Keys (the `credentials` folder) and files outside the folder (`..`) are not copied. The window lists what was left out.
- Locations starting with a drive such as `C:\` are not copied and stay in use where they are, so keep the original folder.
- 0.x settings (with `[[processors]]`) are turned into wiring. Not everything can be converted; what needs fixing by hand is listed in `MIGRATION-NOTES.md` in the profile folder.
- Settings can include instructions to start apps. Bring in only files you made or trust.

### What changed since 2.1
These screens of 2.1 are not in the 3.0.0 window. Wiring and settings you already made stay and keep working.

- Making and saving your own quick effects (three ready-made effects are under **Connections → OBS**)
- Google Sheets settings
- Managing outputs such as subtitles
- Detailed dictionary fields such as part of speech, priority and expiry (edit the TSV directly)

Preparing the game to stream and switching modes became **Setups**. Your modes and their apps appear in the list as setups. What you entered for preparing a game is not carried over, so enter it in a setup. Creating and managing rewards is there too.

The older browser screens (`/gui`) are not in the package.

### Updates and recovery
- Check, update and restore with UNPackageManager from the settings page.
- When an update asks it to close, U.N. Connect stops voice and subtitles and quits, even while hidden. It asks you first if wiring is unsaved or you are streaming or recording.
- If an update was interrupted (`.unpm-transaction` remains), the app tells you so. Recover with standalone UNPackageManager.

</details>
