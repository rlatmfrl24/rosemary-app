import { Badge } from "@astryxdesign/core/Badge";
import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import { Spinner } from "@astryxdesign/core/Spinner";
import { TextInput } from "@astryxdesign/core/TextInput";
import { ToggleButton } from "@astryxdesign/core/ToggleButton";
import { useEffect, useRef, useState } from "react";
import { collectionLabels, errorText } from "../lib/library";
import {
	candidateTitle,
	type QuickAction,
	type QuickCandidate,
	type QuickEdition,
	type QuickFileDetails,
	type QuickMetadata,
	type QuickPreview,
	type QuickResult,
	type QuickSeries,
	quickApprove,
	quickButtonLabels,
	quickPreview,
	quickResume,
	quickStop,
} from "../lib/quick-curation";
import QuickPageImage from "./curation/QuickPageImage";
import RevisionComparison from "./curation/RevisionComparison";

export interface QuickSelection {
	held?: import("../lib/quick-curation").HeldRevisionSource;
	candidates: QuickCandidate[];
	anchor?: string;
	eligibleFileIds?: string[];
}

const changeLabels = {
	unchanged: "동일",
	resolution: "해상도 차이",
	reencoded: "이미지 인코딩 차이",
	changed: "내용 확인 필요",
	leftOnly: "왼쪽에만 있음",
	rightOnly: "오른쪽에만 있음",
};

function EditionHeading({
	edition,
	index,
	recommended,
}: {
	edition: QuickEdition;
	index: number;
	recommended: boolean;
}) {
	return (
		<header className="quick-edition-heading">
			<div className="quick-badges">
				<Badge label={index === 0 ? "왼쪽" : "오른쪽"} />
				<Badge
					label={
						collectionLabels[edition.book.collection] ?? edition.book.collection
					}
				/>
				{recommended && <Badge label="보관 추천" variant="success" />}
			</div>
			<h3>{edition.book.title}</h3>
			{edition.size !== null && (
				<small>{edition.size.toLocaleString()} 바이트</small>
			)}
			<small className="quick-path" title={edition.path}>
				{edition.path}
			</small>
		</header>
	);
}

function DuplicateComparison({
	details,
	disabled,
	submit,
}: {
	details: QuickFileDetails;
	disabled: boolean;
	submit: (action: QuickAction) => void;
}) {
	const { editions, diff, suggestedKeeper, identicalArchive } = details;
	const exact = identicalArchive || diff?.exact === true;
	const [differenceOnly, setDifferenceOnly] = useState(
		Boolean(diff?.rows.some((r) => r.change !== "unchanged")),
	);
	const filtered =
		diff?.rows.filter((row) => !differenceOnly || row.change !== "unchanged") ??
		[];
	const [pageIndex, setPageIndex] = useState(0);
	const row = filtered[pageIndex];
	const [keeper, setKeeper] = useState<string | null>(null);
	const chosen = editions.find((edition) => edition.book.fileId === keeper);
	const loser = editions.find((edition) => edition.book.fileId !== keeper);
	const summary = exact
		? identicalArchive
			? "압축 파일 내용이 동일합니다."
			: "모든 이미지와 페이지 순서가 동일합니다."
		: diff
			? `왼쪽에만 ${diff.leftOnly}쪽 · 오른쪽에만 ${diff.rightOnly}쪽 · 변경 확인 ${diff.changed}쌍${diff.reordered ? " · 페이지 순서 차이" : ""}`
			: "이 압축 형식에서 페이지 차이를 확인할 수 없습니다.";
	const recommendation = suggestedKeeper
		? exact
			? "기존 보관본을 우선합니다."
			: diff && diff.leftOnly + diff.rightOnly > 0
				? "대응하는 페이지를 모두 포함한 판본을 우선합니다."
				: "대응 페이지의 해상도가 더 높은 판본을 우선합니다."
		: exact
			? null
			: "두 판본의 페이지를 비교해 남길 작품을 선택하세요.";
	return (
		<>
			<p className="quick-diff-summary" role="status">
				{summary}
			</p>
			{recommendation && <small>{recommendation}</small>}
			{diff && !diff.complete && !identicalArchive && (
				<Banner
					title="비교할 수 없는 압축 항목이 있어 파일을 정리할 수 없습니다."
					status="warning"
				/>
			)}
			{diff && (
				<fieldset className="quick-actions" aria-label="비교 페이지 이동">
					<ToggleButton
						label="차이만 보기"
						size="sm"
						isPressed={differenceOnly}
						onPressedChange={() => {
							setDifferenceOnly(!differenceOnly);
							setPageIndex(0);
						}}
					/>
					<Button
						label="이전 페이지"
						size="sm"
						variant="secondary"
						isDisabled={pageIndex === 0}
						onClick={() => setPageIndex((index) => index - 1)}
					/>
					<span aria-live="polite">
						{row
							? `${pageIndex + 1} / ${filtered.length} · ${changeLabels[row.change]}`
							: "표시할 차이 없음"}
					</span>
					<Button
						label="다음 페이지"
						size="sm"
						variant="secondary"
						isDisabled={pageIndex >= filtered.length - 1}
						onClick={() => setPageIndex((index) => index + 1)}
					/>
				</fieldset>
			)}
			<div className="quick-comparison">
				{editions.map((edition, index) => (
					<section
						className="quick-edition"
						key={edition.book.fileId}
						data-keeper={keeper === edition.book.fileId}
					>
						<EditionHeading
							edition={edition}
							index={index}
							recommended={suggestedKeeper === edition.book.fileId}
						/>
						{row && (
							<QuickPageImage
								key={(index === 0 ? row.left : row.right)?.number ?? "missing"}
								fileId={edition.book.fileId}
								page={index === 0 ? row.left : row.right}
							/>
						)}
						{edition.storageProblem && (
							<small role="alert">{edition.storageProblem}</small>
						)}
						{exact && !disabled && (
							<ToggleButton
								label="남길 판본 선택"
								aria-label={`${edition.book.title} · ${index === 0 ? "왼쪽" : "오른쪽"} 판본 유지`}
								size="sm"
								isPressed={keeper === edition.book.fileId}
								isDisabled={!edition.finalPath}
								onPressedChange={() => setKeeper(edition.book.fileId)}
							/>
						)}
					</section>
				))}
			</div>
			{!exact && (
				<Banner
					title="동일한 페이지가 확인된 파일만 중복으로 정리할 수 있습니다."
					status="warning"
				/>
			)}
			{chosen && loser && !disabled && (
				<section className="quick-confirmation" aria-label="파일 정리 확인">
					<dl>
						<div>
							<dt>남길 파일 경로</dt>
							<dd>{chosen.finalPath}</dd>
						</div>
						<div>
							<dt>휴지통으로 옮길 파일</dt>
							<dd>{loser.path}</dd>
						</div>
					</dl>
					{chosen.path !== chosen.finalPath && (
						<small>
							새 보관 파일을 검증한 뒤 기존판을 휴지통으로 옮깁니다.
						</small>
					)}
					<Button
						label="이대로 적용"
						variant="primary"
						onClick={() => submit({ type: "keep", fileId: chosen.book.fileId })}
					/>
				</section>
			)}
		</>
	);
}

function SeriesComparison({
	plan,
	disabled,
	onPick,
	submit,
}: {
	plan: QuickSeries;
	disabled: boolean;
	onPick: (candidate: QuickCandidate) => void;
	submit: (action: QuickAction) => void;
}) {
	const old = new Set(plan.before.map((slot) => slot.book.fileId));
	const eligible = plan.eligibleFileIds;
	const issue =
		eligible !== null && plan.issue && !plan.groupIssue
			? "번호가 겹치는 작품은 이번 편입에서 제외했습니다."
			: plan.issue;
	return (
		<>
			<div className="quick-badges">
				<Badge
					label={
						plan.seriesId
							? "기존 시리즈"
							: plan.groupIssue
								? "편입 대상 확인 필요"
								: "새 시리즈"
					}
				/>
				<strong>{plan.name}</strong>
			</div>
			{plan.unordered && <p>순번 미정 · 승인하면 번호 없이 등록합니다.</p>}
			<div className="quick-comparison">
				{[plan.before, plan.after].map((slots, index) => (
					<section className="quick-edition" key={index ? "after" : "before"}>
						<h3>{index ? "편입 후 순서" : "현재 순서"}</h3>
						{slots.length ? (
							<ol
								className="quick-series-order"
								aria-label={index ? "편입 후 순서" : "현재 순서"}
							>
								{slots.map(({ book, position, available }) => (
									<li key={`${book.fileId}:${position}`}>
										<span className="quick-order-number">
											{position ?? "—"}
										</span>
										<span>{book.title}</span>
										{!available && <Badge label="파일 미확인" />}
										{index > 0 && !old.has(book.fileId) && (
											<Badge label="추가" variant="success" />
										)}
									</li>
								))}
							</ol>
						) : (
							<p>등록된 작품이 없습니다.</p>
						)}
					</section>
				))}
			</div>
			{plan.gaps.length > 0 && (
				<small>비어 있는 번호 {plan.gaps.join(", ")}</small>
			)}
			{plan.deferred.length > 0 && (
				<section>
					<h3>이번 편입에서 제외</h3>
					<ul>
						{plan.deferred.map(({ book, position }) => (
							<li key={`${book.fileId}:${position}`}>
								{book.title} ·{" "}
								{collectionLabels[book.collection] ?? book.collection}
							</li>
						))}
					</ul>
				</section>
			)}
			{issue && <Banner title={issue} status="warning" />}
			{plan.conflicts.map((candidate) => (
				<Button
					key={candidate.id}
					label={`같은 번호 비교 · ${candidateTitle(candidate)}`}
					variant="secondary"
					size="sm"
					onClick={() => onPick(candidate)}
				/>
			))}
			{!disabled && eligible !== null && eligible.length > 0 && (
				<Button
					label={
						plan.unordered
							? `${eligible.length}편을 번호 없이 등록`
							: !plan.seriesId
								? `새 시리즈 만들기 · ${eligible.length}권 편입`
								: `확정된 새 작품 ${eligible.length}권 편입`
					}
					variant="primary"
					onClick={() => submit({ type: "enrollNew", fileIds: eligible })}
				/>
			)}
			{!disabled && eligible === null && !plan.issue && (
				<Button
					label="이 순서로 편입"
					variant="primary"
					onClick={() => submit({ type: "enroll" })}
				/>
			)}
			{!disabled && eligible !== null && (
				<Button
					label="이 시리즈 제안 제외"
					variant="secondary"
					onClick={() => submit({ type: "dismissSeries" })}
				/>
			)}
		</>
	);
}

function MetadataEditor({
	current,
	disabled,
	submit,
	saved,
}: {
	current: QuickMetadata;
	disabled: boolean;
	submit: (action: QuickAction) => void;
	saved?: QuickAction;
}) {
	const applied = saved?.type === "saveMetadata" ? saved : null;
	const oldArtist = current.artists.join(", ");
	const oldTags = current.tags.join(", ");
	const [title, setTitle] = useState(current.title);
	const [artists, setArtists] = useState(
		current.suggestedArtists.length
			? current.suggestedArtists.join(", ")
			: oldArtist,
	);
	const [tags, setTags] = useState(oldTags);
	const split = (value: string) =>
		value
			.split(",")
			.map((item) => item.trim())
			.filter(Boolean);
	const action: QuickAction = {
		type: "saveMetadata",
		title: title.trim() === current.title ? null : title.trim(),
		artists: artists.trim() === oldArtist ? null : split(artists),
		tags: tags.trim() === oldTags ? null : split(tags),
	};
	const fields = [
		{
			name: "제목",
			old: current.title,
			next: applied?.title ?? title,
			set: setTitle,
			manual: current.manualTitle,
		},
		{
			name: "작가",
			old: oldArtist,
			next: applied?.artists?.join(", ") ?? artists,
			set: setArtists,
			manual: current.manualArtists,
		},
		{
			name: "태그",
			old: oldTags,
			next: applied?.tags?.join(", ") ?? tags,
			set: setTags,
			manual: current.manualTags,
		},
	];
	return (
		<form
			className="quick-metadata-form"
			onSubmit={(event) => {
				event.preventDefault();
				submit(action);
			}}
		>
			{fields.map((field) => (
				<div className="quick-metadata-row" key={field.name}>
					<div>
						<strong>{field.name}</strong>
						<small>{field.manual ? "수동 입력" : "현재 정보"}</small>
						<p>{field.old || "비어 있음"}</p>
					</div>
					{applied ? (
						<div>
							<small>저장한 정보</small>
							<p>{field.next || "비어 있음"}</p>
						</div>
					) : (
						<TextInput
							label={`변경할 ${field.name}`}
							value={field.next}
							onChange={field.set}
							isDisabled={disabled}
							size="sm"
						/>
					)}
				</div>
			))}
			{current.suggestedArtists.length > 0 && (
				<small>작가 후보 출처 · 파일명 {current.filename}</small>
			)}
			{current.sources.length > 0 && (
				<details className="quick-origins">
					<summary>원본 메타데이터 출처</summary>
					<ul>
						{current.sources.map((source) => (
							<li key={`${source.provider}:${source.nativeId}`}>
								{source.provider} · {source.nativeId}
								{source.originalTitle && <div>{source.originalTitle}</div>}
								{source.japaneseTitle && <div>{source.japaneseTitle}</div>}
							</li>
						))}
					</ul>
				</details>
			)}
			{!disabled && (
				<div className="quick-actions">
					<Button
						label="변경한 정보 저장"
						variant="primary"
						type="submit"
						isDisabled={
							!title.trim() ||
							(!action.title && !action.artists && !action.tags)
						}
					/>
					<small>작가와 태그는 쉼표로 구분합니다.</small>
					{current.title.trim() &&
						current.title.trim() !== "N/A" &&
						(!current.artists.length || !current.tags.length) && (
							<Button
								label="미확인 정보로 검토 완료"
								type="button"
								size="sm"
								variant="secondary"
								isDisabled={Boolean(
									action.title || action.artists || action.tags,
								)}
								onClick={() => submit({ type: "confirmMissingMetadata" })}
							/>
						)}
				</div>
			)}
		</form>
	);
}

export default function QuickCurationDialog({
	selection,
	onDismiss,
	onApplied,
	returningToList = false,
	presentation = "dialog",
}: {
	selection: QuickSelection;
	onDismiss: (reclassified: boolean) => void;
	onApplied: (result: QuickResult) => void;
	returningToList?: boolean;
	presentation?: "dialog" | "page";
}) {
	const [candidate, setCandidate] = useState(
		selection.candidates.length === 1 ? selection.candidates[0] : null,
	);
	const [attempt, setAttempt] = useState(0);
	const [settledAttempt, setSettledAttempt] = useState(0);
	const [preview, setPreview] = useState<QuickPreview | null>(null);
	const [result, setResult] = useState<QuickResult | null>(null);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const activeWork = useRef(false);
	const reclassified = useRef(false);
	const firstCandidate = useRef<HTMLButtonElement>(null);
	const backButton = useRef<HTMLButtonElement>(null);
	const anchor = selection.anchor;
	const heldRun =
		candidate?.id === selection.candidates[0]?.id
			? selection.held?.run
			: undefined;
	const heldIndex = selection.held?.index;
	const eligibleFileIds =
		candidate?.kind === "series" ? selection.eligibleFileIds : undefined;
	useEffect(() => {
		if (!candidate) return;
		let active = true;
		const target = candidate.books.some((book) => book.fileId === anchor)
			? anchor
			: undefined;
		const held =
			heldRun && heldIndex !== undefined
				? { run: heldRun, index: heldIndex }
				: undefined;
		void quickPreview(candidate, target, held, eligibleFileIds).then(
			(value) => {
				if (!active) return;
				if (value.details.type === "files" && value.details.alternative)
					reclassified.current = true;
				setPreview(value);
				setResult(value.result);
				setSettledAttempt(attempt);
			},
			(e) => {
				if (active) {
					setSettledAttempt(attempt);
					setError(errorText(e));
				}
			},
		);
		return () => {
			active = false;
		};
	}, [candidate, anchor, attempt, heldRun, heldIndex, eligibleFileIds]);
	useEffect(() => {
		if (!candidate) firstCandidate.current?.focus();
		else if (presentation === "page")
			backButton.current?.focus({ preventScroll: true });
	}, [candidate, presentation]);
	function pick(next: QuickCandidate | null) {
		setError("");
		setPreview(null);
		setResult(null);
		setCandidate(next);
	}
	function retryPreview() {
		setPreview(null);
		setError("");
		setAttempt((n) => n + 1);
	}
	async function submit(action: QuickAction | "resume" | "stop") {
		if (!preview || activeWork.current) return;
		activeWork.current = true;
		setBusy(true);
		setError("");
		try {
			const saved =
				action === "resume"
					? await quickResume(preview.candidate.id)
					: action === "stop"
						? await quickStop(preview.candidate.id)
						: await quickApprove(preview.candidate.id, preview.token, action);
			setResult(saved);
			onApplied(saved);
		} catch (e) {
			setError(errorText(e));
		} finally {
			activeWork.current = false;
			setBusy(false);
		}
	}
	const details = preview?.details;
	const resultOnly =
		result?.state === "done" ||
		result?.state === "running" ||
		Boolean(result?.state === "held" && result.message);
	const locked = busy || resultOnly;
	const processingRevision =
		returningToList || (busy && candidate?.kind === "revision");
	const title = candidate
		? quickButtonLabels[candidate.kind]
		: "작품 정리 후보";
	function close() {
		if (!activeWork.current && !returningToList)
			onDismiss(reclassified.current);
	}
	const content = (
		<div
			className="quick-dialog-content"
			aria-busy={
				returningToList ||
				busy ||
				attempt !== settledAttempt ||
				Boolean(candidate && !error && !preview)
			}
		>
			{processingRevision ? (
				<div
					className="revision-processing"
					role="status"
					aria-label="개정판 처리 중"
				>
					<Spinner size="lg" />
					<span>
						{returningToList ? "검토 목록 갱신 중…" : "개정판 처리 중…"}
					</span>
				</div>
			) : !candidate ? (
				<ul className="quick-choices">
					{selection.candidates.map((item, index) => (
						<li key={item.id}>
							<Button
								ref={index === 0 ? firstCandidate : undefined}
								size="sm"
								width="100%"
								variant="secondary"
								label={`${quickButtonLabels[item.kind]} · ${candidateTitle(item, anchor)}`}
								onClick={() => pick(item)}
							/>
						</li>
					))}
				</ul>
			) : (
				<>
					{selection.candidates.length > 1 && (
						<Button
							size="sm"
							variant="ghost"
							label="후보 목록"
							isDisabled={busy}
							onClick={() => pick(null)}
						/>
					)}
					{!preview &&
						!error &&
						(heldRun ? (
							<section
								className="revision-preview"
								aria-label="비교 전 첫 페이지"
							>
								<p role="status">
									두 파일의 전체 페이지와 해상도를 대조하고 있습니다.
								</p>
								<div className="revision-page-pair">
									{candidate.books.map((book) => (
										<div key={book.fileId}>
											<strong>{book.title}</strong>
											<QuickPageImage
												fileId={book.fileId}
												page={{ number: 1, width: null, height: null }}
												label={`${book.title} 첫 페이지`}
											/>
										</div>
									))}
								</div>
							</section>
						) : (
							<p role="status">후보의 비교 자료를 불러오는 중입니다.</p>
						))}
					{heldRun && (
						<p className="quick-diff-summary">
							자동 정리 보류 · {candidate.reason}
						</p>
					)}
					{error && (
						<Banner title={error} status="error" role="alert">
							<Button
								size="sm"
								variant="secondary"
								label={
									candidate.kind === "revision" ? "다시 비교" : "새 미리보기"
								}
								onClick={retryPreview}
							/>
						</Banner>
					)}
					{result?.state === "running" && (
						<Banner
							title={
								result.message ?? "승인한 파일 정리 작업을 이어갈 수 있습니다."
							}
							status="warning"
						>
							<Button
								label="파일 확인 후 작업 이어서"
								size="sm"
								variant="secondary"
								isDisabled={busy}
								onClick={() => void submit("resume")}
							/>
							<Button
								label="파일 유지하고 보류"
								size="sm"
								variant="ghost"
								isDisabled={busy}
								onClick={() => void submit("stop")}
							/>
						</Banner>
					)}
					{result?.state === "done" && (
						<Banner
							title={
								result.action.type === "keepSeparate"
									? "서로 다른 작품으로 유지했습니다"
									: "처리 완료"
							}
							status="success"
						>
							{result.action.type === "keepSeparate" &&
								"두 파일은 현재 위치에 있습니다. 이 쌍은 개정판·중복 후보에서 제외됩니다."}
							{result.action.type === "confirmMissingMetadata" &&
								"확인되지 않은 정보는 비워 두고 검토를 마쳤습니다."}
							{result.action.type === "dismissSeries" &&
								"이 구성의 시리즈 제안을 제외했습니다."}
							{result.action.type === "enrollNew" &&
								`새 작품 ${result.action.fileIds.length}권을 시리즈에 편입했습니다. 파일은 현재 위치에 있습니다.`}
							{result.keeperPath && (
								<span className="quick-path">
									보관 파일 {result.keeperPath}
								</span>
							)}
						</Banner>
					)}
					{result?.state === "held" && (
						<Badge label={result.message ?? "보류 중"} />
					)}
					{details?.type === "files" &&
						candidate.kind === "revision" &&
						!resultOnly && (
							<RevisionComparison
								key={preview?.token}
								details={details}
								canHold={result?.state !== "held"}
								disabled={locked || Boolean(error)}
								onRetry={retryPreview}
								onDuplicate={
									details.alternative?.kind === "duplicate"
										? () => {
												if (details.alternative) pick(details.alternative);
											}
										: undefined
								}
								submit={(next) => void submit(next)}
							/>
						)}
					{details?.type === "files" && candidate.kind === "duplicate" && (
						<DuplicateComparison
							key={preview?.token}
							details={details}
							disabled={locked}
							submit={(next) => void submit(next)}
						/>
					)}
					{details?.type === "files" &&
						candidate.kind === "duplicate" &&
						details.alternative &&
						!locked && (
							<Button
								label="개정판으로 비교"
								variant="secondary"
								onClick={() => details.alternative && pick(details.alternative)}
							/>
						)}
					{details?.type === "series" && (
						<SeriesComparison
							plan={details.plan}
							disabled={locked}
							onPick={pick}
							submit={(next) => void submit(next)}
						/>
					)}
					{details?.type === "metadata" && (
						<MetadataEditor
							key={preview?.token}
							current={details.current}
							disabled={locked}
							saved={result?.state === "done" ? result.action : undefined}
							submit={(next) => void submit(next)}
						/>
					)}
					{preview &&
						candidate.kind !== "revision" &&
						!locked &&
						result?.state !== "held" && (
							<div className="quick-actions">
								<Button
									label="보류"
									size="sm"
									variant="secondary"
									onClick={() => void submit({ type: "hold" })}
								/>
							</div>
						)}
				</>
			)}
		</div>
	);
	if (presentation === "page") {
		return (
			<section className="quick-curation-page" aria-label={title}>
				<header>
					<h2>{title}</h2>
					<Button
						ref={backButton}
						label="후보 목록으로"
						size="sm"
						variant="secondary"
						isDisabled={busy || returningToList}
						onClick={close}
					/>
				</header>
				{content}
			</section>
		);
	}
	return (
		<Dialog
			className="quick-curation-dialog"
			isOpen
			aria-label={title}
			purpose="form"
			width={candidate?.kind === "revision" ? 1120 : 960}
			maxHeight="92dvh"
			padding={4}
			onOpenChange={(open) => {
				if (!open) close();
			}}
		>
			<DialogHeader title={title} onOpenChange={close} />
			{content}
		</Dialog>
	);
}
