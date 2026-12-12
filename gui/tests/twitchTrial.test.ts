import assert from "node:assert/strict";
import { trialInputs, type TwitchTrial } from "../src/lib/flowgraph/twitchTrial.ts";
const d: TwitchTrial = {
	event: "channel.raid",
	actor: "guest",
	name: "ゲスト",
	broadcaster: "host",
	viewers: 12,
	rewardId: "reward-id",
	rewardTitle: "ズーム",
	cost: 100,
	text: "こんにちは",
	actorId: "123",
	broadcasterId: "456",
};
const make = (draft: TwitchTrial, id = "unique-1") => trialInputs(draft, "main::events", id, "2026-12-11T00:00:00Z");
const raid = make(d);
assert.deepEqual(raid.__payload__, {
	from_broadcaster_user_id: "123",
	from_broadcaster_user_login: "guest",
	from_broadcaster_user_name: "ゲスト",
	to_broadcaster_user_id: "456",
	to_broadcaster_user_login: "host",
	to_broadcaster_user_name: "host",
	viewers: 12,
});
assert.equal(raid.__actor_login__, "guest");
const follow = make({ ...d, event: "channel.follow" });
assert.equal((follow.__payload__ as any).followed_at, "2026-12-11T00:00:00Z");
assert.equal((follow.__meta__ as any).sub_version, "2");
const reward = make({ ...d, event: "channel.channel_points_custom_reward_redemption.add" });
assert.deepEqual((reward.__payload__ as any).reward, { id: "reward-id", title: "ズーム", cost: 100, prompt: "" });
assert.equal((reward.__payload__ as any).user_input, "こんにちは");
assert.equal((reward.__payload__ as any).status, "unfulfilled");
assert.notEqual((raid.__meta__ as any).message_id, (make(d, "unique-2").__meta__ as any).message_id);
assert.equal((raid.__meta__ as any).simulated, true);
for (const viewers of [0, -1, 1.5, NaN, Infinity]) assert.throws(() => make({ ...d, viewers }));
for (const actor of ["", "has space", "#guest"]) assert.throws(() => make({ ...d, actor }));
assert.throws(() => make({ ...d, event: "channel.channel_points_custom_reward_redemption.add", rewardId: "" }));
assert.throws(() => make({ ...d, event: "channel.channel_points_custom_reward_redemption.add", cost: -1 }));
console.log("Twitch trial: Raid/follow/reward payloads, distinct event IDs and invalid input guards passed");
