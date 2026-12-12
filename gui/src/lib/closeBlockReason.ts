export function closeBlockReason(input: {
	files: Array<{ fq: string | null; root?: string }>;
	mutating: boolean;
	linkedApps: boolean;
	currentPage: string;
}): string {
	const files = input.files.filter((file, i, all) => file.fq && all.findIndex(other => other.fq === file.fq && other.root === file.root) === i);
	const reasons: string[] = [];
	if (files.length) {
		const names = files.map(file => files.some(other => other !== file && other.fq === file.fq && other.root !== file.root)
			? `${file.fq}（保存先: ${file.root ?? "不明"}）` : file.fq);
		reasons.push(`未保存のFlowgraph ${files.length}件: ${names.join("、")}。`);
	}
	if (input.linkedApps) reasons.push("連携アプリ設定に未保存の編集があります。");
	if (input.mutating) reasons.push("Flowgraphの保存・変更処理中です。処理の完了を待ってください。");
	if (!reasons.length) reasons.push(`「${input.currentPage}」の未保存入力、処理中の操作、または開いている確認画面を確認してください。`);
	else reasons.push("編集を保存するか、不要な変更を取り消してから再度終了してください。");
	return reasons.join("\n");
}
