// EventSub payload fields follow Twitch's event reference and the production bridge.
export const trialEvents = [
	{ value: "channel.raid", label: "Raid" },
	{ value: "channel.follow", label: "フォロー" },
	{ value: "channel.channel_points_custom_reward_redemption.add", label: "チャネポ交換" },
] as const;
export type TrialEvent = (typeof trialEvents)[number]["value"];
export type TwitchTrial = {
	event: TrialEvent;
	actor: string;
	name: string;
	broadcaster: string;
	viewers: number;
	rewardId: string;
	rewardTitle: string;
	cost: number;
	text: string;
	actorId: string;
	broadcasterId: string;
};
export function trialInputs(d: TwitchTrial, node: string, id: string, now: string): Record<string, unknown> {
	if (!trialEvents.some((e) => e.value === d.event)) throw Error("このイベントには対応していません。");
	for (const login of [d.actor, d.broadcaster]) {
		if (!/^[a-zA-Z0-9_]{1,25}$/.test(login)) throw Error("ユーザー名はTwitchのログイン名を指定してください。");
	}
	if (!d.name.trim()) throw Error("表示名を入力してください。");
	if (d.event === "channel.raid" && (!Number.isSafeInteger(d.viewers) || d.viewers < 1))
		throw Error("Raid人数は1以上の整数にしてください。");
	if (d.event.endsWith("redemption.add") && (!d.rewardId.trim() || !d.rewardTitle.trim() || !Number.isSafeInteger(d.cost) || d.cost < 0))
		throw Error("報酬ID・名前と0以上の整数のポイント数を指定してください。");
	const actor = { user_id: d.actorId, user_login: d.actor, user_name: d.name };
	const broadcaster = {
		broadcaster_user_id: d.broadcasterId,
		broadcaster_user_login: d.broadcaster,
		broadcaster_user_name: d.broadcaster,
	};
	const payload =
		d.event === "channel.raid"
			? {
					from_broadcaster_user_id: d.actorId,
					from_broadcaster_user_login: d.actor,
					from_broadcaster_user_name: d.name,
					to_broadcaster_user_id: d.broadcasterId,
					to_broadcaster_user_login: d.broadcaster,
					to_broadcaster_user_name: d.broadcaster,
					viewers: d.viewers,
				}
			: d.event === "channel.follow"
				? { ...actor, ...broadcaster, followed_at: now }
				: {
						...actor,
						...broadcaster,
						id,
						user_input: d.text,
						status: "unfulfilled",
						redeemed_at: now,
						reward: { id: d.rewardId, title: d.rewardTitle, cost: d.cost, prompt: "" },
					};
	return {
		__event_type__: d.event,
		__actor_name__: d.name,
		__actor_login__: d.actor,
		__broadcaster_login__: d.broadcaster,
		__payload__: payload,
		__meta__: {
			broadcaster_login: d.broadcaster,
			broadcaster_id: d.broadcasterId,
			ingress_node_id: node,
			event_type: d.event,
			sub_version: d.event === "channel.follow" ? "2" : "1",
			message_id: id,
			message_timestamp: now,
			simulated: true,
		},
	};
}
