import { Badge } from "@astryxdesign/core/Badge";
import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import { Selector } from "@astryxdesign/core/Selector";
import { Tab, TabList } from "@astryxdesign/core/TabList";
import { TextInput } from "@astryxdesign/core/TextInput";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import {
	assignSeries,
	compare,
	createSeriesForBook,
	groups,
	type Organization,
	organization,
	propose,
	type Relation,
	relationLabels,
	type ShelfGroup,
	setArtists,
} from "../lib/curation";
import {
	type CatalogItem,
	errorText,
	openFile,
	queryCatalog,
} from "../lib/library";
import RelationCard from "./RelationCard";

const organizationTabs = [
	{ id: "artists", label: "작가" },
	{ id: "series", label: "시리즈" },
	{ id: "editions", label: "판본·관계" },
] as const;

type OrganizationTab = (typeof organizationTabs)[number]["id"];
export type OrganizationView =
	| { tab: "artists"; fromFilename?: true }
	| { tab: "series" }
	| { tab: "editions"; relationId?: string };

interface ReviewOrganization {
	artistsOnly: boolean;
	title: string;
	disabled: boolean;
	view: OrganizationView | null;
	onOpen: (view: OrganizationView, opener: HTMLButtonElement) => void;
	onDismiss: () => void;
	onClosed: () => void;
	onRelation?: (fileIds: string[], opener: HTMLButtonElement) => boolean;
}

interface OrganizationProps {
	fileId: string;
	revision: number;
	onChanged: () => void;
}

export default function BookOrganization({
	review,
	children,
	...props
}: OrganizationProps & { review?: ReviewOrganization; children?: ReactNode }) {
	const [expanded, setExpanded] = useState(false);
	if (review)
		return (
			<OrganizationPanel {...props} review={review}>
				{children}
			</OrganizationPanel>
		);
	return (
		<details
			className="organization-disclosure"
			onToggle={(e) => setExpanded(e.currentTarget.open)}
		>
			<summary aria-label="선택 작품 모음 관리 열기">
				작가·시리즈·판본 관리
			</summary>
			{expanded && <OrganizationPanel {...props} />}
		</details>
	);
}

function ReviewOrganizationOptions({
	value,
	review,
	children,
}: {
	value: Organization | null;
	review: ReviewOrganization;
	children: ReactNode;
}) {
	const candidates =
		value?.relations.filter(
			(r) => r.state === "pending" || (r.state === "accepted" && r.stale),
		) ?? [];
	const hasLinkedEditions =
		value &&
		(value.editions.some((edition) => edition.editionId !== value.editionId) ||
			value.relations.some((relation) => relation.state === "accepted"));
	const linked =
		value?.editions.filter((e) => e.editionId !== value.editionId) ?? [];
	const relationships =
		value?.relations.filter((r) => r.state !== "rejected") ?? [];
	const options: { tab: OrganizationTab; label: string }[] = [];
	if (!review.artistsOnly && value?.artistOverride)
		options.push({ tab: "artists", label: "작가 표기 관리" });
	if (!review.artistsOnly && value?.series.length)
		options.push({ tab: "series", label: "시리즈 관리" });
	return (
		<>
			{!review.artistsOnly &&
				(value && candidates.length > 0 ? (
					<section
						className="review-relationship-options"
						aria-label="관계 후보"
					>
						<h3>관계 후보</h3>
						<ul className="review-relation-candidates" aria-label="관계 후보">
							{candidates.map((relation) => {
								const other =
									relation.left.editionId === value.editionId
										? relation.right
										: relation.left;
								const kind =
									relationLabels[relation.chosenKind ?? relation.suggestedKind];
								return (
									<li key={relation.id}>
										<Button
											label={`${kind} · ${other.title}`}
											size="sm"
											variant="secondary"
											width="100%"
											aria-haspopup="dialog"
											isDisabled={review.disabled}
											onClick={(e) => {
												if (
													review.onRelation?.(
														other.files.map((file) => file.fileId),
														e.currentTarget,
													)
												)
													return;
												review.onOpen(
													{ tab: "editions", relationId: relation.id },
													e.currentTarget,
												);
											}}
										>
											<span className="review-relation-candidate">
												<span className="review-relation-kind">{kind}</span>
												<span>{other.title}</span>
											</span>
										</Button>
									</li>
								);
							})}
						</ul>
					</section>
				) : (
					hasLinkedEditions && (
						<div className="review-relationship-options">
							<Button
								label="연결된 판본·관계 보기"
								size="sm"
								variant="secondary"
								aria-haspopup="dialog"
								isDisabled={review.disabled}
								onClick={(e) =>
									review.onOpen({ tab: "editions" }, e.currentTarget)
								}
							/>
						</div>
					)
				))}
			{review.artistsOnly &&
				value &&
				(value.series.length > 0 ||
					relationships.length > 0 ||
					linked.length > 0) && (
					<details className="review-file-info">
						<summary>시리즈·판본 정보</summary>
						<ul className="screening-relations">
							{value.series.map((s) => (
								<li key={s.id}>
									{s.name}
									{s.position !== null && ` · ${s.position}권`}
								</li>
							))}
							{linked.map((e) => (
								<li key={e.editionId}>연결된 판본 · {e.title}</li>
							))}
							{relationships.map((r) => (
								<li key={r.id}>
									{relationLabels[r.chosenKind ?? r.suggestedKind]} ·{" "}
									{
										(r.left.editionId === value.editionId ? r.right : r.left)
											.title
									}
								</li>
							))}
						</ul>
					</details>
				)}
			{children}
			{options.length > 0 && (
				<section
					className="review-organization-options"
					aria-label="이 작품의 관리 옵션"
				>
					<h3>이 작품의 관리 옵션</h3>
					<div className="review-actions">
						{options.map(({ tab, label }) => (
							<Button
								key={tab}
								label={label}
								size="sm"
								variant="secondary"
								aria-haspopup="dialog"
								isDisabled={review.disabled}
								onClick={(e) => review.onOpen({ tab }, e.currentTarget)}
							/>
						))}
					</div>
				</section>
			)}
		</>
	);
}

function OrganizationPanel({
	fileId,
	revision,
	onChanged,
	review,
	children,
}: OrganizationProps & { review?: ReviewOrganization; children?: ReactNode }) {
	const [result, setResult] = useState<{
		revision: number;
		attempt: number;
		value: Organization | null;
		error: string;
	}>();
	const [attempt, setAttempt] = useState(0);
	useEffect(() => {
		let active = true;
		void organization(fileId).then(
			(value) => {
				if (active) setResult({ revision, attempt, value, error: "" });
			},
			(e) => {
				if (active)
					setResult({ revision, attempt, value: null, error: errorText(e) });
			},
		);
		return () => {
			active = false;
		};
	}, [fileId, revision, attempt]);
	const loading = result?.revision !== revision || result.attempt !== attempt;
	const content = {
		fileId,
		onChanged,
		value: result?.value ?? null,
		loading,
		loadError: loading ? "" : result.error,
		onRetry: () => setAttempt((n) => n + 1),
	};
	if (!review) return <OrganizationContent {...content} />;
	const { view, onDismiss, onClosed } = review;
	function changeOpen(open: boolean) {
		if (!open) onDismiss();
	}
	return (
		<>
			<ReviewOrganizationOptions value={content.value} review={review}>
				{children}
			</ReviewOrganizationOptions>
			<Dialog
				className="review-organization-dialog"
				isOpen={view !== null}
				onOpenChange={changeOpen}
				ref={(dialog) => {
					if (!dialog) return;
					dialog.addEventListener("close", onClosed);
					return () => dialog.removeEventListener("close", onClosed);
				}}
				width={view?.tab === "editions" ? 960 : 720}
				maxHeight="90dvh"
				padding={4}
				purpose="form"
			>
				<DialogHeader
					title={review.artistsOnly ? "작가 표기 관리" : "작품 관리"}
					subtitle={review.title}
					onOpenChange={changeOpen}
				/>
				{view && (
					<OrganizationContent
						{...content}
						artistsOnly={review.artistsOnly}
						initialView={view}
					/>
				)}
			</Dialog>
		</>
	);
}

function OrganizationContent({
	fileId,
	onChanged,
	value,
	loading,
	loadError,
	onRetry,
	initialView,
	artistsOnly = false,
}: Omit<OrganizationProps, "revision"> & {
	value: Organization | null;
	loading: boolean;
	loadError: string;
	onRetry: () => void;
	initialView?: OrganizationView;
	artistsOnly?: boolean;
}) {
	const prefix = useId();
	const tabbed = initialView !== undefined;
	const [tab, setTab] = useState<string>(initialView?.tab ?? "artists");
	const [showRelationCards, setShowRelationCards] = useState(
		!tabbed || initialView?.tab === "editions",
	);
	const [candidateId, setCandidateId] = useState(
		initialView?.tab === "editions" ? initialView.relationId : undefined,
	);
	const candidate = value?.relations.find((r) => r.id === candidateId);
	const focusEditionsHeading = useRef(false);
	const [artistDraft, setArtistDraft] = useState<string | null>(null);
	const filenameLookup =
		initialView?.tab === "artists" && initialView.fromFilename;
	const canSuggestArtist =
		value?.artists.length === 0 &&
		(!value.artistOverride ||
			(filenameLookup && value.sourceArtists.length === 0));
	const suggestedArtist = canSuggestArtist ? value.artistCandidate : null;
	const artistCandidate = suggestedArtist?.names.join(", ") ?? "";
	const artistInput =
		artistDraft ?? (artistCandidate || value?.artists.join(", ") || "");
	const candidateSource =
		suggestedArtist?.source === "filename" ? "파일명" : "수집 원제";
	const [seriesName, setSeriesName] = useState("");
	const [seriesId, setSeriesId] = useState("");
	const [series, setSeries] = useState<ShelfGroup[]>([]);
	const [position, setPosition] = useState("");
	const [query, setQuery] = useState("");
	const [results, setResults] = useState<CatalogItem[]>([]);
	const [target, setTarget] = useState("");
	const [compared, setCompared] = useState<Relation | null>(null);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const [notice, setNotice] = useState("");
	const pending = useRef(false);
	async function run(
		f: () => Promise<unknown>,
		changed = true,
		message?: string,
	) {
		if (pending.current) return;
		pending.current = true;
		setBusy(true);
		setError("");
		setNotice("");
		try {
			await f();
			if (changed) onChanged();
			if (message) setNotice(message);
		} catch (e) {
			setError(errorText(e));
		} finally {
			pending.current = false;
			setBusy(false);
		}
	}
	function panel(section: string) {
		return tabbed && !artistsOnly
			? {
					role: "tabpanel",
					id: `${prefix}-panel-${section}`,
					"aria-labelledby": `${prefix}-tab-${section}`,
					hidden: tab !== section,
				}
			: {};
	}
	return (
		<section
			className="book-organization"
			aria-label="선택 작품 모음 관리"
			aria-busy={busy || loading}
		>
			{!artistsOnly &&
				(tabbed ? (
					<TabList
						aria-label="작품 관리 항목"
						role="tablist"
						value={tab}
						onChange={(next) => {
							setTab(next);
							if (next === "editions") setShowRelationCards(true);
						}}
						hasDivider
					>
						{organizationTabs.map(({ id, label }) => (
							<Tab
								key={id}
								id={`${prefix}-tab-${id}`}
								value={id}
								label={label}
								panelId={`${prefix}-panel-${id}`}
							/>
						))}
					</TabList>
				) : (
					<h3>작가·시리즈·판본</h3>
				))}
			{value && (
				<fieldset className="organization-controls" disabled={busy || loading}>
					<section className="organization-section" {...panel("artists")}>
						{tabbed && (
							<header>
								<h3>작가 이름 수정</h3>
								<p>
									이 작품을 장서에서 검색하거나 작가별로 모아볼 때 쓰는
									이름입니다. 여러 명이면 쉼표로 구분하세요.
								</p>
							</header>
						)}
						<form
							className="curation-actions"
							onSubmit={(e) => {
								e.preventDefault();
								void run(
									async () => {
										await setArtists(
											fileId,
											artistInput
												.split(",")
												.map((s) => s.trim())
												.filter(Boolean),
										);
										setArtistDraft(null);
									},
									true,
									"작가 표기를 저장했습니다.",
								);
							}}
						>
							<TextInput
								label={tabbed ? "작가 이름" : "작품 작가 (쉼표 구분)"}
								aria-label="작품 작가"
								size="sm"
								description={
									artistCandidate && artistInput === artistCandidate
										? `${candidateSource}에서 찾은 작가 후보`
										: filenameLookup && canSuggestArtist && !artistCandidate
											? "파일명과 수집 원제에서 확인할 수 있는 작가명이 없습니다."
											: undefined
								}
								value={artistInput}
								{...{ maxLength: 2000 }}
								onChange={setArtistDraft}
							/>
							<Button
								label="작가 저장"
								size="sm"
								variant="secondary"
								type="submit"
								isDisabled={busy}
							/>
							{value.artistOverride && (
								<Button
									label={
										tabbed ? "수집 당시 이름으로 복원" : "원천 작가로 복원"
									}
									size="sm"
									variant="secondary"
									type="button"
									isDisabled={busy}
									onClick={() =>
										void run(
											async () => {
												await setArtists(fileId, null);
												setArtistDraft(null);
											},
											true,
											"수집 당시 작가 이름으로 복원했습니다.",
										)
									}
								/>
							)}
						</form>
						<small>
							{tabbed ? "수집 당시 작가명" : "원천 표기"} ·{" "}
							{value.sourceArtists.join(", ") || "없음"}
						</small>
					</section>
					{!artistsOnly && (
						<>
							<section className="organization-section" {...panel("series")}>
								{tabbed ? (
									<header>
										<h3>시리즈에 작품 넣기</h3>
										<p>
											시리즈 이름과 권·편 순서를 입력해 새 시리즈를 만들거나,
											기존 시리즈를 찾아 이 작품을 추가하세요.
										</p>
									</header>
								) : (
									<p>
										시리즈 묶음은 별도로 관리됩니다. 관계 판단을 해제해도 여기서
										등록한 시리즈는 유지됩니다.
									</p>
								)}
								{tabbed && <h4>현재 시리즈</h4>}
								{tabbed && value.series.length === 0 && (
									<p>등록된 시리즈가 없습니다.</p>
								)}
								{value.series.map((s) => (
									<div key={s.id} className="curation-actions">
										<span>
											{s.name} · 순서 {s.position ?? "미지정"}
										</span>
										<Button
											label="순서 변경"
											type="button"
											size="sm"
											variant="secondary"
											isDisabled={busy}
											onClick={() => {
												setSeriesId(s.id);
												setSeriesName(s.name);
												setSeries([
													{ id: s.id, name: s.name, works: 0, files: 0 },
												]);
												setPosition(
													s.position === null ? "" : String(s.position),
												);
											}}
										/>
										<Button
											label="시리즈에서 빼기"
											type="button"
											size="sm"
											variant="secondary"
											isDisabled={busy}
											onClick={() =>
												void run(
													() => assignSeries(fileId, s.id, null, true),
													true,
													"이 작품을 해당 시리즈에서 뺐습니다.",
												)
											}
										/>
									</div>
								))}
								<div className="curation-actions">
									<TextInput
										label={tabbed ? "시리즈 이름" : "작품 시리즈 검색"}
										isLabelHidden={!tabbed}
										size="sm"
										aria-label="작품 시리즈 검색"
										placeholder="시리즈 이름"
										value={seriesName}
										{...{ maxLength: 200 }}
										onChange={(name) => {
											setSeriesName(name);
											setSeriesId("");
											setSeries([]);
										}}
									/>
									<Button
										label="시리즈 찾기"
										size="sm"
										variant="secondary"
										type="button"
										isDisabled={busy}
										onClick={() =>
											void run(async () => {
												const matches = (await groups("series", seriesName))
													.items;
												setSeries(matches);
												setSeriesId("");
												if (!matches.length)
													setNotice(
														"일치하는 시리즈가 없습니다. 새 시리즈를 만들 수 있습니다.",
													);
											}, false)
										}
									/>
									<Button
										label="새 시리즈로 편입"
										size="sm"
										variant="secondary"
										type="button"
										isDisabled={busy || !seriesName.trim()}
										onClick={() =>
											void run(
												async () => {
													const s = await createSeriesForBook(
														seriesName,
														fileId,
														position === "" ? null : Number(position),
													);
													setSeries([s]);
													setSeriesId(s.id);
												},
												true,
												"새 시리즈를 만들고 이 작품을 추가했습니다.",
											)
										}
									/>
								</div>
								<div className="curation-actions">
									<Selector
										id="curation-work-series"
										label="작품 시리즈"
										isLabelHidden={!tabbed}
										size="sm"
										value={seriesId}
										isDisabled={busy || loading}
										options={[
											{ value: "", label: "시리즈 선택" },
											...series.map((s) => ({ value: s.id, label: s.name })),
										]}
										onChange={setSeriesId}
									/>
									<label className="organization-order">
										{tabbed && <span>권·편 순서 (선택)</span>}
										<input
											className="order-input"
											type="number"
											min={0}
											max={99999}
											aria-label="시리즈 순서"
											placeholder="순서"
											value={position}
											onChange={(e) => setPosition(e.target.value)}
										/>
									</label>
									<Button
										label="시리즈에 저장"
										size="sm"
										variant="secondary"
										type="button"
										isDisabled={busy || !seriesId}
										onClick={() =>
											void run(
												() =>
													assignSeries(
														fileId,
														seriesId,
														position === "" ? null : Number(position),
													),
												true,
												"이 작품을 시리즈에 저장했습니다.",
											)
										}
									/>
								</div>
							</section>
							{candidateId ? (
								<section
									className="organization-section organization-candidate-comparison"
									{...panel("editions")}
								>
									<header className="organization-candidate-heading">
										<h3>관계 후보 비교</h3>
										<Button
											label="전체 판본·관계 보기"
											size="sm"
											variant="ghost"
											onClick={() => {
												focusEditionsHeading.current = true;
												setCandidateId(undefined);
											}}
										/>
									</header>
									{candidate ? (
										<RelationCard
											key={`${candidate.id}:${candidate.version}`}
											relation={candidate}
											selectedFileId={fileId}
											disabled={busy || loading}
											onChanged={onChanged}
										/>
									) : (
										!loading && (
											<p>이 후보가 현재 작품의 관계 목록에서 사라졌습니다.</p>
										)
									)}
								</section>
							) : (
								<section
									className="organization-section"
									{...panel("editions")}
								>
									{tabbed ? (
										<header>
											<h3
												tabIndex={-1}
												ref={(heading) => {
													if (heading && focusEditionsHeading.current) {
														focusEditionsHeading.current = false;
														heading.focus();
													}
												}}
											>
												판본 확인과 작품 연결
											</h3>
											<p>
												번역본·개정본처럼 같은 작품의 여러 버전을 판본으로
												관리합니다. 이어지는 다른 작품에는 후속편 관계를 지정할
												수 있습니다.
											</p>
										</header>
									) : (
										<p>함께 묶인 판본 {value.editions.length}개</p>
									)}
									{value.editions.map((b) => (
										<div
											key={b.editionId}
											className={tabbed ? "organization-edition" : undefined}
										>
											<span>
												<strong>{b.title}</strong>
												{tabbed && b.editionId === value.editionId && (
													<Badge label="현재 판본" />
												)}
											</span>
											{b.files.map((f) => (
												<Button
													label="판본 열기"
													size="sm"
													variant="ghost"
													type="button"
													key={f.fileId}
													isDisabled={busy || f.state !== "available"}
													onClick={() =>
														void run(() => openFile(f.fileId), false)
													}
												/>
											))}
										</div>
									))}
									<details
										className={tabbed ? "organization-comparison" : undefined}
										open={tabbed || undefined}
									>
										<summary>다른 장서와 관계 지정·페이지 비교</summary>
										{tabbed && (
											<p>
												제목이나 작가로 비교할 파일을 찾으세요. 비교 결과에서
												관계 종류와 이전·이후 방향을 확인하고 승인하면 장서에
												기록됩니다.
											</p>
										)}
										<form
											className="curation-actions"
											onSubmit={(e) => {
												e.preventDefault();
												setTarget("");
												void run(async () => {
													const matches = (
														await queryCatalog(query, "all", 0)
													).items.filter((i) => i.fileId !== fileId);
													setResults(matches);
													if (!matches.length)
														setNotice("비교할 장서를 찾지 못했습니다.");
												}, false);
											}}
										>
											<TextInput
												label={tabbed ? "비교할 제목·작가" : "비교할 장서 검색"}
												isLabelHidden={!tabbed}
												size="sm"
												aria-label="비교할 장서 검색"
												{...{ maxLength: 512 }}
												value={query}
												onChange={setQuery}
												placeholder="비교할 제목·작가"
											/>
											<Button
												label="비교 대상 찾기"
												size="sm"
												variant="secondary"
												type="submit"
												isDisabled={busy}
											/>
										</form>
										<Selector
											id="curation-compare-target"
											label="페이지 비교 대상"
											isLabelHidden={!tabbed}
											value={target}
											isDisabled={busy || loading}
											options={[
												{
													value: "",
													label: "비교할 파일 선택 (검색 결과 최대 50개)",
												},
												...results.map((b) => ({
													value: b.fileId,
													label: `${b.title} · ${b.artists.join(", ")} · ${b.fileId.slice(-8)}`,
												})),
											]}
											onChange={setTarget}
										/>
										<Button
											label="선택 파일과 비교"
											size="sm"
											variant="secondary"
											type="button"
											isDisabled={busy || !target}
											onClick={() =>
												void run(async () =>
													setCompared(await compare(fileId, target)),
												)
											}
										/>
										<Button
											label="관계 직접 지정"
											type="button"
											size="sm"
											variant="secondary"
											isDisabled={busy || !target}
											onClick={() =>
												void run(async () => {
													setCompared(await propose(fileId, target));
													setNotice(
														"관계 후보를 준비했습니다. 아래에서 종류와 방향을 확인해주세요.",
													);
												})
											}
										/>
									</details>
									{showRelationCards &&
										compared &&
										!value.relations.some((r) => r.id === compared.id) && (
											<RelationCard
												key={`${compared.id}:${compared.version}`}
												relation={compared}
												disabled={busy || loading}
												onChanged={onChanged}
											/>
										)}{" "}
									{showRelationCards &&
										value.relations.map((r) => (
											<RelationCard
												key={`${r.id}:${r.version}`}
												relation={r}
												disabled={busy || loading}
												onChanged={onChanged}
											/>
										))}
								</section>
							)}
						</>
					)}
				</fieldset>
			)}
			{notice && <p role="status">{notice}</p>}
			{!value && loading && <p role="status">묶음 정보를 확인하고 있습니다…</p>}
			{loadError && (
				<>
					<Banner role="alert" status="error" title={loadError} />
					<Button
						label="관리 정보 다시 불러오기"
						size="sm"
						variant="secondary"
						onClick={onRetry}
					/>
				</>
			)}
			{error && <Banner role="alert" status="error" title={error} />}
		</section>
	);
}
