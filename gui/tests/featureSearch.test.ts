import assert from "node:assert/strict";
import { FEATURES, matchingFeatures } from "../src/lib/featureCatalog.ts";

assert.deepEqual(matchingFeatures("   "), FEATURES);
for (const [query, target] of [
	["Ｆｌｏｗｇｒａｐｈ　Ｓｔｕｄｉｏ", "flowgraph-studio"],
	["口パク", "flowgraph-studio"],
	["Twitch イベント", "preflight"],
	["レイド", "preflight"],
	["試運転", "preflight"],
	["イベント通知", "feature-library"],
	["Twitchイベントを試す", "preflight"],
]) {
	assert.deepEqual(matchingFeatures(query).map(feature => feature.id), [target]);
}
assert.deepEqual(matchingFeatures("Twitch 見つからない語"), []);
for (const feature of FEATURES) {
	assert.ok(matchingFeatures(feature.label).includes(feature));
}
