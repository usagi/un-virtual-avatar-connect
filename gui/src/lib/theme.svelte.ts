import { createDailyTheme } from "../vendor/unuit/theme-daily";
import { dailyChoices, type DailyChoice } from "../vendor/unuit/theme-choice";

const DAILY_KEY = "vac.gui.daily.v1";
const STORAGE_KEY = "vac.gui.theme";

export const VAC_THEMES = [
	{ id: "system", label: "System", tone: "OS に合わせる", description: "GUI だけを OS の明暗に合わせる。配信映像は変わらない。" },
	{ id: "annular-eclipse", label: "金環蝕", tone: "Dark", description: "暗い作業環境向けの共通配色。" },
	{ id: "midnight-sun", label: "白夜", tone: "Light", description: "明るい作業環境向けの共通配色。" },
	{
		id: "standard",
		label: "Standard",
		tone: "標準 / 低ノイズ",
		description: "情報を見分けやすく、長時間の操作にも適した従来テーマ。",
	},
	{
		id: "dark-crimson",
		label: "Dark Crimson",
		tone: "赤黒金 / cool dark",
		description: "配信画面に置いて映える暗色テーマ。警告色と競合しない範囲で赤と金を使う。",
	},
	{
		id: "light-silver",
		label: "Light Silver",
		tone: "白青銀 / cool light",
		description: "明るい作業環境向け。清潔で硬質な印象を優先する。",
	},
	{
		id: "soft-cute",
		label: "Soft Cute",
		tone: "かわいい / custom",
		description: "柔らかい色味と角丸を少し増やす。情報密度と操作性は崩さない。",
	},
] as const;

export type VacThemeId = (typeof VAC_THEMES)[number]["id"];

const isDaily = (id: unknown): id is DailyChoice => dailyChoices.some((choice) => choice === id);

function readStoredTheme(): VacThemeId {
	if (typeof window === "undefined") return "system";
	try {
		const old = localStorage.getItem(STORAGE_KEY);
		const legacy = old === "dr-usagi-default" ? "standard" : VAC_THEMES.find(({ id }) => id === old && !isDaily(id))?.id;
		const saved = localStorage.getItem(DAILY_KEY);
		if (saved === null) return legacy ?? (old === null ? "system" : "standard");
		try {
			const record = JSON.parse(saved);
			// A preference edited by an older binary takes precedence.
			if (record?.legacy === old && VAC_THEMES.some(({ id }) => id === record.choice)) return record.choice;
		} catch {
			console.warn("Invalid VAC appearance record");
		}
		return legacy ?? "standard";
	} catch {
		console.warn("VAC appearance storage unavailable");
		return "standard";
	}
}

class VacThemeStore {
	current: VacThemeId = $state(readStoredTheme());
	error = $state("");
	private daily = createDailyTheme((theme) => {
		const app = document.getElementById("app")!;
		app.dataset.unTheme = theme;
		app.dataset.unBridge = "series";
		document.documentElement.dataset.vacTheme = theme === "midnight-sun" ? "light-silver" : "standard";
	});

	private sync = (event: StorageEvent) => {
		if (event.key === null || event.key === STORAGE_KEY || event.key === DAILY_KEY) {
			this.apply(readStoredTheme());
		}
	};

	constructor() {
		if (typeof window === "undefined") return;
		this.apply(this.current);
		window.addEventListener("storage", this.sync);
	}

	dispose() {
		this.daily.dispose();
		window.removeEventListener("storage", this.sync);
	}

	set(id: VacThemeId): void {
		try {
			// One atomic write. Old versions keep their own, readable preference.
			const record = JSON.stringify({ choice: id, legacy: localStorage.getItem(STORAGE_KEY) });
			localStorage.setItem(DAILY_KEY, record);
			if (localStorage.getItem(DAILY_KEY) !== record) throw new Error("Theme read-back failed");
			this.apply(id);
		} catch {
			this.error = "テーマを保存できなかった。ブラウザーの保存設定を確認してください。";
		}
	}

	private apply(id: VacThemeId) {
		this.current = id;
		this.error = "";
		if (isDaily(id)) {
			this.daily.set(id);
		} else {
			this.daily.dispose();
			const app = document.getElementById("app")!;
			delete app.dataset.unTheme;
			delete app.dataset.unBridge;
			document.documentElement.dataset.vacTheme = id;
		}
	}
}

export const vacThemeStore = new VacThemeStore();
if (import.meta.hot) import.meta.hot.dispose(() => vacThemeStore.dispose());
