import { Badge } from "@astryxdesign/core/Badge";
import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput";
import { Selector } from "@astryxdesign/core/Selector";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useState } from "react";
import {
	compare,
	decide,
	type EditionBrief,
	groups,
	type Relation,
	type RelationKind,
	relationLabels,
	type ShelfGroup,
	saveSeries,
} from "../lib/curation";
import { errorText, openFile } from "../lib/library";
import RelationComparison from "./RelationComparison";

const relationOptions = Object.entries(relationLabels).map(
	([value, label]) => ({
		value,
		label,
	}),
);

export default function RelationCard({
	relation: r,
	onChanged,
	compact = false,
	disabled = false,
	selectedFileId,
}: {
	relation: Relation;
	onChanged: (result?: Relation) => void;
	compact?: boolean;
	disabled?: boolean;
	selectedFileId?: string;
}) {
	const [kind, setKind] = useState<RelationKind>(
		r.chosenKind ?? r.suggestedKind,
	);
	const [reverse, setReverse] = useState(false);
	const [series, setSeries] = useState("");
	const [seriesName, setSeriesName] = useState("");
	const [choices, setChoices] = useState<ShelfGroup[]>([]);
	const [operation, setOperation] = useState<"compare" | "update" | null>(null);
	const [error, setError] = useState("");
	const busy = operation !== null;
	const unavailable = disabled || busy;
	async function run(
		action: () => Promise<Relation> | Promise<void>,
		work: "compare" | "update" = "update",
	) {
		if (unavailable) return;
		setOperation(work);
		setError("");
		try {
			const result = await action();
			onChanged(result ?? undefined);
		} catch (e) {
			setError(errorText(e));
		} finally {
			setOperation(null);
		}
	}
	function comparisonFile(edition: EditionBrief) {
		const selected = edition.files.find(
			(file) => file.fileId === selectedFileId,
		);
		if (selected) return selected.state === "available" ? selected : undefined;
		return edition.files.find((file) => file.state === "available");
	}
	const left = comparisonFile(r.left);
	const right = comparisonFile(r.right);
	const directed = ["pages_added", "revised", "revision", "sequel"].includes(
		kind,
	);
	const [first, second] = reverse ? [r.right, r.left] : [r.left, r.right];
	const stateLabel =
		r.state === "accepted"
			? "승인됨"
			: r.state === "rejected"
				? "거절됨"
				: "검토 대기";
	const approvalEffect =
		kind === "sequel"
			? "시리즈를 선택하면 두 작품을 앞편과 후속편으로 연결합니다."
			: kind === "related"
				? "두 작품을 관련 작품으로 연결합니다."
				: "두 파일을 같은 작품의 판본으로 묶습니다.";
	return (
		<Card
			className="relation-card"
			role="article"
			padding={3}
			data-relation-id={r.id}
			aria-busy={busy}
		>
			<header className="relation-summary">
				<div className="relation-badges">
					<Badge label={relationLabels[r.chosenKind ?? r.suggestedKind]} />
					<Badge
						label={stateLabel}
						variant={r.state === "accepted" ? "success" : "neutral"}
					/>
					<Badge
						label={
							r.confidence === "content"
								? "파일 내용 근거"
								: r.confidence === "source"
									? "출처 근거"
									: "직접 확인 필요"
						}
					/>
					{r.stale && <Badge variant="warning" label="근거 변경 · 재검토" />}
				</div>
				<p className="relation-reason">{r.reason}</p>
			</header>
			<div className="relation-workspace">
				<RelationComparison
					relation={r}
					selectedFileId={selectedFileId}
					disabled={unavailable}
					comparing={operation === "compare"}
					onOpen={(id) => void run(() => openFile(id))}
					onCompare={
						left && right
							? () =>
									void run(() => compare(left.fileId, right.fileId), "compare")
							: undefined
					}
				/>
				<section className="relation-decision" aria-label="관계 처리">
					<h4>관계 처리</h4>
					<div className="curation-actions">
						<Selector
							label="판정할 관계"
							size="sm"
							value={kind}
							options={relationOptions}
							isDisabled={unavailable}
							onChange={(value) => {
								setKind(value as RelationKind);
								if (value === "sequel")
									void groups("series")
										.then((p) => setChoices(p.items))
										.catch((e) => setError(errorText(e)));
							}}
						/>
						<CheckboxInput
							label="방향 뒤집기"
							size="sm"
							value={reverse}
							isDisabled={unavailable}
							onChange={setReverse}
						/>
					</div>
					<p className="relation-decision-effect">{approvalEffect}</p>
					{directed && (
						<ol className="relation-direction" aria-label="승인할 작품 순서">
							<li>
								<span>{kind === "sequel" ? "앞편" : "기준 판본"}</span>
								<strong>{first.title}</strong>
							</li>
							<li>
								<span>{kind === "sequel" ? "후속편" : "이후 판본"}</span>
								<strong>{second.title}</strong>
							</li>
						</ol>
					)}
					{kind === "sequel" && (
						<div className="curation-actions">
							<TextInput
								label="시리즈 검색"
								aria-label="후속편 시리즈 이름"
								size="sm"
								value={seriesName}
								isDisabled={unavailable}
								{...{ maxLength: 200 }}
								onChange={setSeriesName}
							/>
							<Button
								label="시리즈 찾기"
								type="button"
								size="sm"
								variant="secondary"
								isDisabled={unavailable}
								onClick={() =>
									void run(async () =>
										setChoices((await groups("series", seriesName)).items),
									)
								}
							/>
							<Selector
								label="후속편 시리즈"
								size="sm"
								value={series}
								isDisabled={unavailable}
								options={[
									{ value: "", label: "시리즈 선택" },
									...choices.map((s) => ({ value: s.id, label: s.name })),
								]}
								onChange={setSeries}
							/>
							<Button
								label="새 시리즈 만들기"
								type="button"
								size="sm"
								variant="secondary"
								isDisabled={unavailable || !seriesName.trim()}
								onClick={() =>
									void run(async () => {
										const s = await saveSeries(null, seriesName);
										setChoices([s]);
										setSeries(s.id);
									})
								}
							/>
						</div>
					)}
					<fieldset
						className="curation-actions relation-work-actions"
						aria-label="선택 후보 작업"
					>
						<Button
							label={compact ? "승인" : "이 관계로 승인"}
							type="button"
							size="sm"
							variant="primary"
							isDisabled={unavailable || (kind === "sequel" && !series)}
							onClick={() =>
								void run(() =>
									decide(r, {
										action: "approve",
										kind,
										seriesId: kind === "sequel" ? series : null,
										reverse,
									}),
								)
							}
						/>
						<Button
							label={compact ? "거절" : "관계 아님"}
							type="button"
							size="sm"
							variant="secondary"
							isDisabled={unavailable}
							onClick={() => void run(() => decide(r, { action: "reject" }))}
						/>
						{r.state !== "pending" && (
							<Button
								label="판단 해제"
								type="button"
								size="sm"
								variant="ghost"
								isDisabled={unavailable}
								onClick={() => void run(() => decide(r, { action: "reset" }))}
							/>
						)}
					</fieldset>
				</section>
			</div>
			{error && <Banner role="alert" status="error" title={error} />}
		</Card>
	);
}
