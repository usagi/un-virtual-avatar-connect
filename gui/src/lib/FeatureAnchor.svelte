<script lang="ts">
	import { tick, type Snippet } from "svelte";
	import { tabNavStore } from "./tabs.svelte";
	let { id, children }: { id: string; children: Snippet } = $props();
	let element: HTMLDivElement;
	$effect(() => {
		const request = tabNavStore.featureFocus;
		if (request?.id !== id) return;
		let cancelled = false;
		void tick().then(() => {
			if (cancelled || !element) return;
			for (let parent = element.parentElement; parent; parent = parent.parentElement) {
				if (parent instanceof HTMLDetailsElement) parent.open = true;
			}
			// Reserve room before the async source list arrives, so scrolling is not clamped at the page end.
			element.focus({ preventScroll: true });
			element.scrollIntoView({ block: id === "feature-library" || id === "preview" ? "start" : "center" });
		});
		return () => {
			cancelled = true;
		};
	});
</script>

<div bind:this={element} data-feature={id} tabindex="-1" class="min-w-0 scroll-mt-24 rounded focus:outline-2 focus:outline-primary-500">
	{@render children()}
</div>

<style>
	[data-feature="preview"]:focus { min-height: calc(100vh - 10rem); }
</style>
