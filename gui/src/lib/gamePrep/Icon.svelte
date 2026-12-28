<script lang="ts">
	const paths = {
		game: "M7 6h10c3 0 4 6 5 11 0 3-3 4-5 1l-2-2H9l-2 2c-2 3-5 2-5-1C3 12 4 6 7 6Z M6 11h4m-2-2v4m8-1h.1M18 10h.1",
		chat: "M4 4h16v13H9l-5 4Z M8 9h8M8 12h5",
		close: "M6 6l12 12M6 18 18 6",
		arrow: "m10 6 6 6-6 6",
		back: "M19 12H5m6-6-6 6 6 6",
		settings: "M4 7h8m4 0h4M4 17h4m4 0h8 M12 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0 M8 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
		search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6",
		add: "M12 5v14M5 12h14",
		ok: "m4 12 5 5 11-11",
		alert: "M12 7v6m0 4v.1M12 2 1 21h22Z",
		live: "M12 11a1 1 0 1 1 0 2 1 1 0 0 1 0-2M8 8a6 6 0 0 0 0 8m8 0a6 6 0 0 0 0-8M5 5a10 10 0 0 0 0 14m14 0a10 10 0 0 0 0-14",
		refresh: "M20 10a8 8 0 1 0-2 8 M20 4v6h-6",
	};
	let { name, size = 18 }: { name: keyof typeof paths; size?: number } = $props();
</script>

<svg
	width={size}
	height={size}
	viewBox="0 0 24 24"
	fill="none"
	stroke="currentColor"
	stroke-width="1.8"
	stroke-linecap="round"
	stroke-linejoin="round"
	aria-hidden="true"><path d={paths[name]} /></svg
>
