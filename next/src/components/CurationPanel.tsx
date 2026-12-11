import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Selector } from "@astryxdesign/core/Selector";
import { TextInput } from "@astryxdesign/core/TextInput";
import { ToggleButton } from "@astryxdesign/core/ToggleButton";
import { useEffect, useRef, useState } from "react";
import type { useCuration } from "../app/useCuration";
import {
	accept,
	type Relation,
	type RelationKind,
	relationLabels,
	saveSeries,
	setAlias,
} from "../lib/curation";
import RelationCard from "./RelationCard";
import RelationTable from "./RelationTable";
import SeriesCandidateDialog from "./SeriesCandidateDialog";

const relationOptions = [
	{ value: "", label: "전체 관계" },
	...Object.entries(relationLabels).map(([value, label]) => ({ value, label })),
];

function SeriesRename({
	name,
	busy,
	onSave,
}: {
	name: string;
	busy: boolean;
	onSave: (name: string) => void;
}) {
	const [draft, setDraft] = useState(name);
	return (
		<form
			className="curation-actions"
			onSubmit={(event) => {
				event.preventDefault();
				onSave(draft);
			}}
		>
			<TextInput
				label={`${name} 시리즈 이름`}
				isLabelHidden
				size="sm"
				value={draft}
				onChange={setDraft}
				isRequired
				{...{ maxLength: 200, required: true }}
			/>
			<Button label="이름 저장" type="submit" size="sm" isDisabled={busy} />
		</form>
	);
}

export default function CurationPanel({
	model,
	tabs,
	relationKinds,
}: {
	model: ReturnType<typeof useCuration>;
	tabs?: readonly string[];
	relationKinds?: readonly RelationKind[];
}) {
	const {
		onChanged,
		onGroup,
		tab,
		setTab,
		kind,
		setKind,
		reloadCandidates,
		offset,
		setOffset,
		page,
		setPage,
		shelves,
		setShelves,
		query,
		setQuery,
		setSubmitted,
		error,
		busy,
		loading,
		selected,
		setSelected,
		aliasFrom,
		setAliasFrom,
		aliasTo,
		setAliasTo,
		seriesName,
		setSeriesName,
		grouped,
		total,
		run,
	} = model;
	const [focusedId, setFocusedId] = useState("");
	const [updated, setUpdated] = useState<Relation | null>(null);
	const [findingSeries, setFindingSeries] = useState(false);
	const detailHeading = useRef<HTMLHeadingElement>(null);
	const focused =
		page?.items.find((r) => r.id === focusedId) ??
		(updated?.id === focusedId ? updated : null);
	const controlsDisabled = busy || loading;
	const visibleRelationOptions =
		relationKinds?.map((value) => ({ value, label: relationLabels[value] })) ??
		relationOptions;
	useEffect(() => {
		if (!focusedId || !matchMedia("(max-width: 1023px)").matches) return;
		detailHeading.current?.focus({ preventScroll: true });
		detailHeading.current?.scrollIntoView({ block: "start" });
	}, [focusedId]);
	function clearFocus() {
		setFocusedId("");
		setUpdated(null);
	}
	function movePage(next: number) {
		clearFocus();
		setSelected([]);
		setOffset(next);
	}

	return (
		<section
			className="curation-panel"
			aria-label="작품 관계와 모아보기"
			aria-busy={busy || loading}
		>
			<fieldset className="curation-toolbar" aria-label="작품 관계 보기와 필터">
				<div className="curation-views">
					{Object.entries({
						pending: "확인할 관계",
						accepted: "승인한 관계",
						rejected: "거절한 관계",
						artist: "작가별",
						series: "시리즈별",
					})
						.filter(([key]) => !tabs || tabs.includes(key))
						.map(([key, label]) => (
							<ToggleButton
								label={label}
								key={key}
								size="sm"
								isPressed={tab === key}
								isDisabled={busy}
								onPressedChange={() => {
									if (tab === key) return;
									setFindingSeries(false);
									setTab(key);
									movePage(0);
									setPage(null);
									setShelves(null);
									setSubmitted("");
									setQuery("");
								}}
							/>
						))}
				</div>
				{!tabs && tab === "series" && (
					<div className="curation-tools">
						<Button
							label="후보 찾기"
							aria-label="시리즈 후보 찾기"
							aria-haspopup="dialog"
							type="button"
							size="sm"
							variant="secondary"
							isDisabled={controlsDisabled}
							onClick={() => setFindingSeries(true)}
						/>
					</div>
				)}
				{!grouped && (
					<div className="curation-tools">
						{visibleRelationOptions.length > 1 && (
							<Selector
								label="관계 종류"
								size="sm"
								options={visibleRelationOptions}
								value={kind ?? ""}
								isDisabled={busy}
								onChange={(value) => {
									setKind((value || null) as RelationKind | null);
									movePage(0);
									setPage(null);
								}}
							/>
						)}
						<Button
							label="후보 갱신"
							size="sm"
							variant="secondary"
							type="button"
							isDisabled={controlsDisabled}
							onClick={() => {
								setUpdated(null);
								reloadCandidates();
							}}
						/>
						{tab === "pending" && (
							<Button
								label={`선택한 관계 일괄 승인 (${selected.length})`}
								type="button"
								size="sm"
								variant="secondary"
								isDisabled={controlsDisabled || selected.length === 0}
								onClick={() =>
									void run(() =>
										accept(
											page?.items.filter((r) => selected.includes(r.id)) ?? [],
										),
									)
								}
							/>
						)}
					</div>
				)}
			</fieldset>
			{grouped ? (
				<>
					<form
						className="curation-actions"
						onSubmit={(e) => {
							e.preventDefault();
							setSubmitted(query);
							setOffset(0);
						}}
					>
						<TextInput
							label="모음 검색"
							aria-label="모음 검색"
							size="sm"
							{...{ maxLength: 200 }}
							value={query}
							onChange={setQuery}
						/>
						<Button label="찾기" size="sm" variant="secondary" type="submit" />
					</form>
					<div className="shelf-grid">
						{shelves?.items.map((g) => (
							<Card key={g.id} padding={2}>
								<Button
									label={`${g.name} · ${g.works}작품 / ${g.files}파일`}
									size="sm"
									variant="ghost"
									type="button"
									onClick={() =>
										onGroup({
											kind: tab as "artist" | "series",
											id: g.id,
											name: g.name,
										})
									}
								/>
								{tab === "series" && (
									<SeriesRename
										name={g.name}
										busy={busy}
										onSave={(name) => void run(() => saveSeries(g.id, name))}
									/>
								)}
							</Card>
						))}
					</div>
					{tab === "artist" ? (
						<details>
							<summary>작가의 다른 표기 통합</summary>
							<p>
								원천 작가명은 보존하며, 이후 작품에도 같은 표기를 적용합니다.
								연결 해제는 기존 표기를 입력한 뒤 누르세요.
							</p>
							<form
								className="curation-actions"
								onSubmit={(e) => {
									e.preventDefault();
									void run(() => setAlias(aliasFrom, aliasTo));
								}}
							>
								<TextInput
									label="기존 작가 표기"
									isLabelHidden
									size="sm"
									aria-label="기존 작가 표기"
									placeholder="기존 표기"
									value={aliasFrom}
									onChange={setAliasFrom}
									isRequired
									{...{ maxLength: 200, required: true }}
								/>
								<TextInput
									label="통합 작가명"
									isLabelHidden
									size="sm"
									aria-label="통합 작가명"
									placeholder="통합 작가명"
									value={aliasTo}
									onChange={setAliasTo}
									isRequired
									{...{ maxLength: 200, required: true }}
								/>
								<Button
									label="표기 통합"
									type="submit"
									size="sm"
									variant="secondary"
									isDisabled={busy}
								/>
								<Button
									label="표기 연결 해제"
									type="button"
									size="sm"
									variant="secondary"
									isDisabled={busy || !aliasFrom.trim()}
									onClick={() => void run(() => setAlias(aliasFrom, null))}
								/>
							</form>
						</details>
					) : (
						<form
							className="curation-actions"
							onSubmit={(e) => {
								e.preventDefault();
								void run(async () => {
									await saveSeries(null, seriesName);
									setSeriesName("");
								});
							}}
						>
							<TextInput
								label="새 시리즈"
								aria-label="새 시리즈 이름"
								size="sm"
								isRequired
								{...{ maxLength: 200, required: true }}
								value={seriesName}
								onChange={setSeriesName}
							/>
							<Button
								label="시리즈 만들기"
								type="submit"
								size="sm"
								variant="secondary"
								isDisabled={busy}
							/>
						</form>
					)}
				</>
			) : (
				<div className="curation-layout">
					<RelationTable
						items={page?.items ?? []}
						selected={selected}
						focusedId={focusedId}
						bulk={tab === "pending"}
						disabled={controlsDisabled}
						onFocus={(id) => {
							setUpdated(null);
							setFocusedId(id);
						}}
						onSelect={(id, checked) =>
							setSelected((ids) =>
								checked ? [...ids, id] : ids.filter((value) => value !== id),
							)
						}
					/>
					{(focused || Boolean(page?.items.length)) && (
						<aside className="curation-detail" aria-label="선택한 후보 상세">
							{focused ? (
								<>
									<div className="curation-detail-header">
										<h2 ref={detailHeading} tabIndex={-1}>
											후보 상세
										</h2>
										<Button
											label="상세 닫기"
											type="button"
											size="sm"
											variant="ghost"
											onClick={() => {
												clearFocus();
												document
													.getElementById(`relation-${focusedId}`)
													?.focus();
											}}
										/>
									</div>
									<fieldset
										className="curation-detail-controls"
										disabled={controlsDisabled}
									>
										<RelationCard
											key={`${focused.id}:${focused.version}`}
											relation={focused}
											compact
											disabled={controlsDisabled}
											onChanged={(result) => {
												if (result) setUpdated(result);
												onChanged();
											}}
										/>
									</fieldset>
								</>
							) : (
								<p>후보를 선택하세요.</p>
							)}
						</aside>
					)}
				</div>
			)}
			{loading && <p role="status">불러오는 중…</p>}
			{!loading && total === 0 && (
				<p>{grouped ? "표시할 항목이 없습니다." : "표시할 후보가 없습니다."}</p>
			)}
			{error && <Banner role="alert" status="error" title={error} />}
			{total > 50 && (
				<nav className="pagination" aria-label="작품 관계 페이지">
					<Button
						label="관계 이전"
						size="sm"
						variant="secondary"
						type="button"
						isDisabled={busy || loading || offset === 0}
						onClick={() => movePage(Math.max(0, offset - 50))}
					/>
					<span>
						{total
							? `${offset + 1}–${Math.min(offset + 50, total)} / ${total}`
							: "0개"}
					</span>
					<Button
						label="관계 다음"
						size="sm"
						variant="secondary"
						type="button"
						isDisabled={busy || loading || offset + 50 >= total}
						onClick={() => movePage(offset + 50)}
					/>
				</nav>
			)}
			{tab === "series" && findingSeries && (
				<SeriesCandidateDialog
					onClose={() => setFindingSeries(false)}
					onRegistered={(series) => {
						setFindingSeries(false);
						setQuery(series.name);
						setSubmitted(series.name);
						setOffset(0);
						setShelves(null);
						onChanged();
					}}
				/>
			)}
		</section>
	);
}
