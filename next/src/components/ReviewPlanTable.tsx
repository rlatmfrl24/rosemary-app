import { Button } from "@astryxdesign/core/Button";
import { Selector } from "@astryxdesign/core/Selector";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useMemo, useState } from "react";
import { displayPath } from "../lib/library";
import type {
	ReviewCandidate,
	ReviewExecutionItem,
} from "../lib/review-session";

const filterLabels = {
	rereview: "재검토",
	trash: "휴지통 이동",
	series: "시리즈 연결",
	relation: "판본 관계",
	retain: "보관",
	keep: "현재 위치 유지",
	defer: "보류",
} as const;
const fileName = (path: string) =>
	displayPath(path).split(/[\\/]/).filter(Boolean).at(-1) || displayPath(path);

export function PlanPath({ path, label }: { path: string; label?: string }) {
	const full = displayPath(path);
	const compact = full.split(/[\\/]/).filter(Boolean).slice(-2).join(" / ");
	return (
		<details className="plan-path">
			<summary title={full}>{label ?? compact}</summary>
			<small>{full}</small>
		</details>
	);
}

function groupFiles(
	items: ReviewExecutionItem[],
	candidates: ReviewCandidate[],
) {
	const files = new Map<string, ReviewExecutionItem[]>();
	const byFile = new Map<string, ReviewCandidate[]>();
	const byId = new Map(
		candidates.map((candidate) => [candidate.id, candidate]),
	);
	for (const item of items) {
		const actions = files.get(item.fileId);
		if (actions) actions.push(item);
		else files.set(item.fileId, [item]);
	}
	for (const candidate of candidates) {
		for (const book of candidate.books) {
			const linked = byFile.get(book.fileId);
			if (linked) linked.push(candidate);
			else byFile.set(book.fileId, [candidate]);
		}
	}
	// A blocked file stays on its own row. Only an explicitly planned removal
	// and its matching relationship belong to the keeper's entry.
	const grouped = new Map(
		Array.from(files, ([id, actions]) => [id, [...actions]]),
	);
	for (const [fileId, actions] of files) {
		const trash = actions.find((action) => action.kind === "trash");
		if (!trash?.keeperId || trash.keeperId === fileId) continue;
		const keeperActions = files.get(trash.keeperId);
		if (
			!keeperActions?.some(
				(row) => row.kind === "retain" || row.kind === "keep",
			)
		)
			continue;
		const samePair = actions.every(
			(action) =>
				(action.kind === "relation" || action.kind === "trash") &&
				action.keeperId === trash.keeperId &&
				action.candidateId === trash.candidateId &&
				action.status === "pending" &&
				!action.error,
		);
		if (
			!samePair ||
			keeperActions.some(
				(action) => action.status !== "pending" || action.error,
			)
		)
			continue;
		grouped.get(trash.keeperId)?.push(...actions);
		grouped.delete(fileId);
	}
	function priority(actions: ReviewExecutionItem[]) {
		if (
			actions.some(
				(row) =>
					row.status === "rereview" || row.kind === "rereview" || row.error,
			)
		)
			return 0;
		if (actions.some((row) => row.kind === "trash")) return 1;
		if (actions.some((row) => row.kind === "series")) return 2;
		if (actions.some((row) => row.kind === "relation")) return 3;
		return actions.every((row) => row.kind === "defer") ? 5 : 4;
	}
	const ordered = Array.from(grouped).sort(
		([, left], [, right]) => priority(left) - priority(right),
	);

	return ordered.map(([id, actions]) => {
		const keeperId = actions.find((row) => row.kind === "trash")?.keeperId;
		const keeper = (file: string) =>
			files
				.get(file)
				?.find((action) => action.kind === "retain" || action.kind === "keep");
		const related = new Map<string, ReviewCandidate>();
		for (const action of actions) {
			for (const candidate of byFile.get(action.fileId) ?? [])
				related.set(candidate.id, candidate);
			const candidate = byId.get(action.candidateId);
			if (candidate) related.set(candidate.id, candidate);
		}
		const kinds = new Set(actions.map((action) => action.kind));
		if (actions.some((action) => action.status === "rereview" || action.error))
			kinds.add("rereview");
		const search = actions
			.flatMap((row) => [
				row.title,
				row.sourcePath,
				row.targetPath,
				row.seriesName,
				row.replacedTitle,
			])
			.filter(Boolean)
			.join(" ")
			.normalize("NFKC")
			.toLocaleLowerCase();
		return {
			id,
			actions,
			kinds,
			search,
			keeper: keeper(id) ?? (keeperId ? keeper(keeperId) : undefined),
			targets: [...related.values()],
		};
	});
}

type PlanRow = ReturnType<typeof groupFiles>[number];

function Changes({ actions }: { actions: ReviewExecutionItem[] }) {
	const trash = actions.filter((row) => row.kind === "trash");
	return (
		<>
			{actions.map((action) => {
				const samePair = (row: ReviewExecutionItem) =>
					row.fileId === action.fileId &&
					row.candidateId === action.candidateId &&
					row.keeperId === action.keeperId;
				if (action.kind === "relation" && trash.some(samePair)) return null;
				if (action.kind === "trash") {
					const relation = actions.find(
						(row) => row.kind === "relation" && samePair(row),
					);
					return (
						<details
							key={action.key}
							className="plan-action plan-trash"
							data-kind="trash"
							data-trash-file={action.fileId}
						>
							<summary>
								<span>
									휴지통 이동
									{action.status === "pending" && !action.error
										? " 예정"
										: " 재검토"}
								</span>{" "}
								<strong>{action.title}</strong>
							</summary>
							<div className="plan-trash-info">
								<small>파일 ID {action.fileId}</small>
								<PlanPath label="원본 경로" path={action.sourcePath} />
								{action.targetPath && (
									<PlanPath label="휴지통 경로" path={action.targetPath} />
								)}
								{relation && <small>{relation.detail}</small>}
							</div>
						</details>
					);
				}
				return (
					<div key={action.key} className="plan-action" data-kind={action.kind}>
						{action.kind === "series" ? (
							<>
								<span>
									{action.replacedTitle ? "기존 권 교체" : "시리즈 연결"}
								</span>{" "}
								<strong>
									{action.seriesName}{" "}
									{action.position == null
										? "(순번 미정)"
										: `${String(action.position)}권`}
								</strong>
								{action.replacedTitle && (
									<small>기존본 {action.replacedTitle}</small>
								)}
							</>
						) : action.kind === "keep" ? (
							"현재 위치 유지"
						) : (
							action.detail || filterLabels[action.kind]
						)}
					</div>
				);
			})}
			{Array.from(
				new Set(actions.flatMap((row) => (row.error ? [row.error] : []))),
			).map((error) => (
				<small key={error} className="session-error">
					{error}
				</small>
			))}
		</>
	);
}

function EditChoices({
	row,
	disabled,
	onEdit,
}: {
	row: PlanRow;
	disabled: boolean;
	onEdit: (candidate: ReviewCandidate) => void;
}) {
	const { targets, id, actions } = row;
	if (!targets.length) return null;
	const controls = targets.map((candidate) => {
		const stage =
			candidate.phase === "series"
				? "시리즈"
				: candidate.phase === "revisions"
					? "개정판"
					: "중복";
		const counterpart =
			candidate.phase === "series"
				? candidate.seriesName
				: candidate.books.find((book) => book.fileId !== id)?.title;
		const target = [stage, counterpart, candidate.decision ? null : "미선택"]
			.filter(Boolean)
			.join(" · ");
		return (
			<Button
				key={candidate.id}
				label={targets.length === 1 ? "선택 수정" : target}
				aria-label={`${actions[0].title} · ${target} 선택 수정`}
				size="sm"
				variant="ghost"
				isDisabled={disabled}
				onClick={() => onEdit(candidate)}
			/>
		);
	});
	return targets.length === 1 ? (
		controls[0]
	) : (
		<details className="plan-edits">
			<summary>
				선택 수정 <small>{targets.length}</small>
			</summary>
			<div>{controls}</div>
		</details>
	);
}

export default function PreviewTable({
	items,
	candidates,
	disabled,
	onEdit,
}: {
	items: ReviewExecutionItem[];
	candidates: ReviewCandidate[];
	disabled: boolean;
	onEdit: (candidate: ReviewCandidate) => void;
}) {
	const rows = useMemo(
		() => groupFiles(items, candidates),
		[items, candidates],
	);
	const [filter, setFilter] = useState("all");
	const [query, setQuery] = useState("");
	const options = useMemo(() => {
		const all = [{ value: "all", label: "모든 결정" }];
		for (const [value, label] of Object.entries(filterLabels)) {
			const count = rows.filter((row) =>
				row.kinds.has(value as keyof typeof filterLabels),
			).length;
			if (count) all.push({ value, label: `${label} (${count})` });
		}
		return all;
	}, [rows]);
	const needle = query.trim().normalize("NFKC").toLocaleLowerCase();
	const filtered = rows.filter(
		(row) =>
			(filter === "all" ||
				row.kinds.has(filter as keyof typeof filterLabels)) &&
			(!needle || row.search.includes(needle)),
	);
	const filtering = filter !== "all" || !!needle;
	return (
		<>
			<div className="plan-tools">
				<p className="plan-work-count" aria-live="polite">
					{filtering
						? `${filtered.length}편 표시 · 승인 대상 전체 ${rows.length}편`
						: `전체 ${rows.length}편`}
				</p>
				<div className="plan-filters">
					<TextInput
						label="작품명, 파일명 또는 경로 검색"
						isLabelHidden
						placeholder="작품명, 파일명 또는 경로"
						size="sm"
						value={query}
						onChange={setQuery}
					/>
					<Selector
						id="plan-kind"
						label="결정 필터"
						isLabelHidden
						size="sm"
						value={filter}
						options={options}
						onChange={setFilter}
					/>
				</div>
			</div>
			<div className="session-plan-scroll">
				<table className="session-plan-table">
					<caption className="review-sr-only">작품별 최종 보관 계획</caption>
					<thead>
						<tr>
							<th scope="col">작품</th>
							<th scope="col">적용할 결정</th>
							<th scope="col">최종 파일</th>
							<th scope="col">
								<span className="review-sr-only">선택 수정</span>
							</th>
						</tr>
					</thead>
					<tbody>
						{filtered.map((row) => {
							const { id, actions, keeper } = row;
							return (
								<tr
									key={id}
									data-file={id}
									data-issue={row.kinds.has("rereview")}
								>
									<th scope="row">
										<strong>{actions[0].title}</strong>
										<PlanPath label="원본 경로" path={actions[0].sourcePath} />
									</th>
									<td data-label="적용할 결정">
										<Changes actions={actions} />
									</td>
									<td data-label="최종 파일" data-empty={!keeper}>
										{keeper ? (
											<>
												<span className="plan-filename">
													{fileName(keeper.targetPath ?? keeper.sourcePath)}
												</span>
												{keeper.targetPath ? (
													<PlanPath
														path={keeper.targetPath}
														label={
															displayPath(keeper.targetPath)
																.split(/[\\/]/)
																.slice(0, -1)
																.filter(Boolean)
																.slice(-2)
																.join(" / ") || "전체 경로"
														}
													/>
												) : (
													<small>목적지 미정</small>
												)}
											</>
										) : null}
									</td>
									<td data-label="선택 수정" data-empty={!row.targets.length}>
										<EditChoices
											row={row}
											disabled={disabled}
											onEdit={onEdit}
										/>
									</td>
								</tr>
							);
						})}
					</tbody>
				</table>
				{!filtered.length && (
					<div className="plan-empty">
						<p role="status">
							{filtering
								? "조건에 맞는 작품이 없습니다."
								: "표시할 보관 계획이 없습니다."}
						</p>
						{filtering && (
							<Button
								label="필터 초기화"
								variant="secondary"
								size="sm"
								onClick={() => {
									setQuery("");
									setFilter("all");
								}}
							/>
						)}
					</div>
				)}
			</div>
		</>
	);
}
