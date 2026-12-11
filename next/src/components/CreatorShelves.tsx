import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import { Icon } from "@astryxdesign/core/Icon";
import { Pagination } from "@astryxdesign/core/Pagination";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { initialCreatorView } from "../lib/creator-shelves";
import {
	CREATOR_PAGE,
	type Creator,
	type CreatorPage,
	type CreatorSeries,
	creatorDirectory,
	creatorSeriesBooks,
	creatorShelf,
	creatorTypes,
	followCreator,
	seriesCredit,
} from "../lib/creator-shelves";
import type { GroupFilter } from "../lib/curation";
import { errorText } from "../lib/library";
import "./creator-shelves.css";

type View = typeof initialCreatorView;
const collate = new Intl.Collator("ko", { numeric: true, sensitivity: "base" });
function orderCreators(a: Creator, b: Creator) {
	return (
		Number(b.following) - Number(a.following) ||
		b.workCount - a.workCount ||
		collate.compare(a.name, b.name) ||
		a.kind.localeCompare(b.kind)
	);
}
const keyOf = (c: Creator) => `${c.kind}/${c.key}`;
const norm = (s: string) =>
	s.normalize("NFKC").toLowerCase().trim().replace(/\s+/g, " ");
const count = (n: number) => n.toLocaleString("ko-KR");
const language = (s: string | null) =>
	({
		korean: "한국어",
		english: "영어",
		japanese: "일본어",
		chinese: "중국어",
	})[s?.toLowerCase() ?? ""] ||
	s ||
	"—";
const skipLoad = () => null;

function useShelfData<T>(
	key: string,
	load: () => Promise<T> | null,
	revision: number,
) {
	const [result, save] = useState<{
		key: string;
		value: T | null;
		error: string;
	} | null>(null);
	const latestRevision = useRef(revision);
	latestRevision.current = revision;
	useEffect(() => {
		let active = true;
		load()?.then(
			(value) => {
				if (active && revision === latestRevision.current)
					save({ key, value, error: "" });
			},
			(cause) => {
				if (active && revision === latestRevision.current)
					save({ key, value: null, error: errorText(cause) });
			},
		);
		return () => {
			active = false;
		};
	}, [key, load, revision]);
	return result?.key === key
		? {
				...result,
				update: (apply: (value: T) => T) =>
					save((current) =>
						current?.key === key && current.value !== null
							? { ...current, value: apply(current.value) }
							: current,
					),
			}
		: null;
}
function BookPages({
	page,
	setOffset,
	label,
}: {
	page: CreatorPage;
	setOffset: (n: number) => void;
	label: string;
}) {
	return page.total > CREATOR_PAGE ? (
		<Pagination
			label={label}
			page={page.offset / CREATOR_PAGE + 1}
			pageSize={CREATOR_PAGE}
			totalItems={page.total}
			variant="count"
			size="sm"
			onChange={(n) => setOffset((n - 1) * CREATOR_PAGE)}
		/>
	) : null;
}
function Books({
	page,
	volumes = false,
	onOpen,
}: {
	page: CreatorPage;
	volumes?: boolean;
	onOpen: (id: string) => void;
}) {
	return (
		<div className="creator-work-table">
			<table aria-label={volumes ? "권별 작품" : "개별 작품"}>
				<thead>
					<tr>
						{volumes && <th scope="col">순번</th>}
						<th scope="col">작품명</th>
						<th scope="col" className="creator-lang">
							언어
						</th>
						<th scope="col">쪽수</th>
					</tr>
				</thead>
				<tbody>
					{page.items.map((b) => (
						<tr key={b.fileId}>
							{volumes && (
								<td className="creator-position">{b.position ?? "미정"}</td>
							)}
							<td>
								<button
									className="creator-book-link"
									type="button"
									data-file-id={b.fileId}
									onClick={() => onOpen(b.fileId)}
								>
									{b.title}
									{volumes && (
										<small className="creator-book-credit">
											{b.artists.length
												? `작가 · ${b.artists.join(", ")}`
												: b.circles.length
													? `서클 · ${b.circles.join(", ")}`
													: "작가 미확인"}
										</small>
									)}
								</button>
							</td>
							<td className="creator-lang">{language(b.language)}</td>
							<td>{b.pages === null ? "—" : `${count(b.pages)}쪽`}</td>
						</tr>
					))}
				</tbody>
			</table>
		</div>
	);
}
export function SeriesVolumes({
	series,
	credit,
	offset,
	onOffset,
	onClose,
	onLibrary,
	revision,
}: {
	series: Pick<CreatorSeries, "id" | "name" | "registeredName" | "workCount">;
	credit?: string;
	offset: number;
	onOffset: (n: number) => void;
	onClose: () => void;
	onLibrary: (f: GroupFilter, id?: string) => void;
	revision: number;
}) {
	const load = useCallback(
		() => creatorSeriesBooks(series.id, offset),
		[series.id, offset],
	);
	const result = useShelfData(`${series.id}/${offset}`, load, revision);
	const group: GroupFilter = {
		kind: "series",
		id: series.id,
		name: series.registeredName,
	};
	return (
		<Dialog
			isOpen
			width="min(94vw, 820px)"
			maxHeight="88dvh"
			padding={3}
			aria-label="시리즈 권별 작품"
			purpose="form"
			onOpenChange={(open) => {
				if (!open) onClose();
			}}
		>
			<DialogHeader
				title={series.name}
				subtitle={`수록작 ${count(series.workCount)}권${credit ? ` · ${credit}` : ""}`}
			/>
			{series.name !== series.registeredName && (
				<p className="creator-muted">등록명 · {series.registeredName}</p>
			)}
			{result?.error ? (
				<Banner status="error" title={result.error} role="alert" />
			) : result?.value ? (
				<>
					{result.value.total ? (
						<Books
							page={result.value}
							volumes
							onOpen={(id) => onLibrary(group, id)}
						/>
					) : (
						<p>표시할 수록작이 없습니다.</p>
					)}
					<BookPages
						page={result.value}
						label="수록작 페이지"
						setOffset={onOffset}
					/>
				</>
			) : (
				<p role="status">수록작을 불러오는 중…</p>
			)}
			<div className="creator-dialog-actions">
				<Button label="닫기" size="sm" variant="ghost" onClick={onClose} />
				<Button
					label="장서에서 전체 작품 보기"
					variant="secondary"
					size="sm"
					isDisabled={!series.workCount}
					onClick={() => onLibrary(group)}
				/>
			</div>
		</Dialog>
	);
}
function SeriesCards({
	series,
	onSelect,
}: {
	series: CreatorSeries[];
	onSelect: (s: CreatorSeries) => void;
}) {
	const [more, setMore] = useState(false);
	return (
		<>
			<ul className="creator-series-cards">
				{(more ? series : series.slice(0, 4)).map((s, i) => (
					<li key={s.id}>
						<button
							type="button"
							data-series-id={s.id}
							onClick={() => onSelect(s)}
							aria-label={`${s.name} 수록작 ${s.workCount}권 보기`}
						>
							<span
								className={`creator-jacket tone-${i % 3}`}
								aria-hidden="true"
							>
								<span>{Array.from(s.name.trim())[0]}</span>
							</span>
							<span className="creator-card-text">
								<strong>{s.name}</strong>
								<small>
									수록작 {count(s.workCount)}권
									{seriesCredit(s) && ` · ${seriesCredit(s)}`}
								</small>
								<span>권별 보기 →</span>
							</span>
						</button>
					</li>
				))}
			</ul>
			{series.length > 4 && (
				<Button
					label={
						more ? "시리즈 접기" : `시리즈 ${count(series.length)}개 모두 보기`
					}
					size="sm"
					variant="ghost"
					onClick={() => setMore(!more)}
				/>
			)}
		</>
	);
}

export default function CreatorShelves({
	revision,
	view,
	onView,
	onChanged,
	onLibrary,
	onSeries,
}: {
	revision: number;
	view: View;
	onView: (value: View) => void;
	onChanged: () => void;
	onLibrary: (g?: GroupFilter, id?: string) => void;
	onSeries: () => void;
}) {
	const directory = useShelfData("directory", creatorDirectory, revision);
	const change = (patch: Partial<View>) => onView({ ...view, ...patch });
	const filtered = useMemo(() => {
		const query = norm(view.query);
		return (directory?.value ?? [])
			.filter(
				(c) =>
					(view.kind === "all" || c.kind === view.kind) &&
					(!view.only || c.following) &&
					norm(c.name).includes(query),
			)
			.sort(orderCreators);
	}, [directory?.value, view.query, view.only, view.kind]);
	const page = Math.min(
		view.page,
		Math.max(0, Math.ceil(filtered.length / CREATOR_PAGE) - 1),
	);
	const shown = filtered.slice(page * CREATOR_PAGE, (page + 1) * CREATOR_PAGE);
	const selected = shown.find((c) => keyOf(c) === view.selected) ?? shown[0];
	const uncredited = selected?.kind === "uncredited";
	const booksLabel = uncredited ? "전체 작품" : "개별 작품";
	const id = selected ? keyOf(selected) : "";
	const kind = selected?.kind;
	const key = selected?.key;
	const offset = id === view.selected ? view.offset : 0;
	const load = useCallback(
		() => (kind && key ? creatorShelf(kind, key, offset) : null),
		[kind, key, offset],
	);
	const shelf = useShelfData(`${id}/${offset}`, id ? load : skipLoad, revision);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const pending = useRef(false);
	const latestView = useRef(view);
	latestView.current = view;
	const list = useRef<HTMLUListElement>(null);
	const heading = useRef<HTMLHeadingElement>(null);
	const trigger = useRef<HTMLButtonElement | null>(null);
	const [compact, setCompact] = useState(
		() => matchMedia("(max-width: 850px)").matches,
	);
	const [picker, setPicker] = useState(false);
	useEffect(() => {
		const media = matchMedia("(max-width: 850px)");
		const update = () => {
			setCompact(media.matches);
			setPicker(false);
		};
		media.addEventListener("change", update);
		return () => media.removeEventListener("change", update);
	}, []);
	const openSeries = shelf?.value?.series.find((s) => s.id === view.series);
	function select(c: Creator, close = true) {
		change({ selected: keyOf(c), offset: 0, series: "", volumeOffset: 0 });
		setError("");
		if (compact && close) {
			setPicker(false);
			heading.current?.focus();
		}
	}
	async function flip() {
		if (!selected || pending.current) return;
		pending.current = true;
		setBusy(true);
		setError("");
		try {
			const following = !selected.following;
			await followCreator(selected.kind, selected.name, following);
			const mark = (items: Creator[]) =>
				items.map((c) => (keyOf(c) === id ? { ...c, following } : c));
			directory?.update(mark);
			if (latestView.current === view) {
				const ix = mark(filtered)
					.filter((c) => !view.only || c.following)
					.sort(orderCreators)
					.findIndex((c) => keyOf(c) === id);
				change({
					selected: ix < 0 ? "" : id,
					page: ix < 0 ? 0 : Math.floor(ix / CREATOR_PAGE),
				});
			}
			onChanged();
		} catch (e) {
			setError(errorText(e));
		} finally {
			pending.current = false;
			setBusy(false);
		}
	}
	function reset(patch: Partial<View>) {
		change({
			selected: "",
			page: 0,
			offset: 0,
			series: "",
			volumeOffset: 0,
			...patch,
		});
		setError("");
	}
	const groups = [
		{ following: true, title: "관심" },
		{ following: false, title: "일반" },
	];
	return (
		<section className="creator-browser" aria-label="작가/서클 서가">
			<aside className="creator-directory" aria-label="작가·서클 목록">
				<div className="creator-dir-head">
					<h2>작가·서클</h2>
					{compact && (
						<Button
							size="sm"
							variant="secondary"
							label={picker ? "목록 접기" : "서가 선택"}
							aria-expanded={picker}
							onClick={() => setPicker(!picker)}
						/>
					)}
				</div>
				{(!compact || picker) && (
					<div className="creator-picker">
						<TextInput
							type="search"
							label="작가·서클 이름 검색"
							isLabelHidden
							placeholder="작가·서클 이름 검색"
							startIcon={<Icon icon="search" />}
							value={view.query}
							onChange={(query) => reset({ query })}
						/>
						<fieldset className="creator-filters" aria-label="명의 유형">
							{(
								["all", "artist", "circle", "joint", "uncredited"] as const
							).map((k) => (
								<button
									type="button"
									key={k}
									aria-pressed={view.kind === k}
									onClick={() => reset({ kind: k })}
								>
									{k === "all"
										? "전체"
										: k === "uncredited"
											? "작가 미상"
											: creatorTypes[k]}
								</button>
							))}
						</fieldset>
						<div className="creator-list-meta">
							<span>{count(filtered.length)}개 서가</span>
							<label>
								<input
									type="checkbox"
									checked={view.only}
									onChange={(e) => reset({ only: e.target.checked })}
								/>{" "}
								관심만
							</label>
						</div>
						{directory?.error && (
							<Banner title={directory.error} role="alert" status="error" />
						)}
						<ul className="creator-list" ref={list} aria-label="서가 목록">
							{groups.map((group) => {
								const rows = shown.filter(
									(c) => c.following === group.following,
								);
								return (
									rows.length > 0 && (
										<li key={group.title}>
											<h3 className="creator-group-title">
												{group.following ? "★ 관심" : "일반 서가"}
											</h3>
											<ul>
												{rows.map((c) => (
													<li key={keyOf(c)}>
														<button
															type="button"
															className="creator-entry"
															data-kind={c.kind}
															data-key={c.key}
															aria-pressed={id === keyOf(c)}
															tabIndex={id === keyOf(c) ? 0 : -1}
															onClick={() => select(c)}
															onKeyDown={(e) => {
																const i = shown.indexOf(c);
																const ix = {
																	ArrowDown: Math.min(shown.length - 1, i + 1),
																	ArrowUp: Math.max(0, i - 1),
																	Home: 0,
																	End: shown.length - 1,
																}[e.key];
																if (ix === undefined) return;
																e.preventDefault();
																select(shown[ix], false);
																list.current
																	?.querySelectorAll<HTMLButtonElement>(
																		"button",
																	)
																	[ix]?.focus();
															}}
														>
															<span
																className="creator-avatar"
																aria-hidden="true"
															>
																{Array.from(c.name)
																	.slice(0, 2)
																	.join("")
																	.toUpperCase()}
															</span>
															<span className="creator-entry-name">
																<b>{c.name}</b>
																<small>
																	{creatorTypes[c.kind]}
																	{c.following && <strong>★ 관심</strong>}
																</small>
															</span>
															<span className="creator-number">
																{count(c.workCount)}
															</span>
														</button>
													</li>
												))}
											</ul>
										</li>
									)
								);
							})}
						</ul>
						{directory && !directory.error && shown.length === 0 && (
							<p className="creator-muted">조건에 맞는 서가가 없습니다.</p>
						)}
						{filtered.length > CREATOR_PAGE && (
							<Pagination
								label="작가·서클 페이지"
								page={page + 1}
								pageSize={CREATOR_PAGE}
								totalItems={filtered.length}
								size="sm"
								variant="count"
								onChange={(n) => reset({ page: n - 1 })}
							/>
						)}
					</div>
				)}
			</aside>
			<div className="creator-panel">
				<div className="creator-index">
					<Button
						label="전체 시리즈"
						size="sm"
						variant="ghost"
						endContent={<Icon icon="chevronRight" />}
						onClick={onSeries}
					/>
				</div>
				{!directory ? (
					<p role="status">작가·서클을 불러오는 중…</p>
				) : !selected ? (
					<p className="creator-empty">표시할 서가가 없습니다.</p>
				) : (
					<>
						<header className="creator-profile">
							<div>
								<small>{creatorTypes[selected.kind]} 서가</small>
								<h2 ref={heading} tabIndex={-1}>
									{selected.name}
								</h2>
								<p>
									서가 작품 <b>{count(selected.workCount)}개</b>
								</p>
							</div>
							{!uncredited && (
								<button
									type="button"
									className="creator-follow"
									aria-pressed={selected.following}
									aria-disabled={busy}
									onClick={() => void flip()}
								>
									<span aria-hidden="true">
										{selected.following ? "★" : "☆"}
									</span>{" "}
									{selected.following ? "관심 해제" : "관심 등록"}
								</button>
							)}
						</header>
						{error && <Banner role="alert" status="error" title={error} />}
						{!shelf ? (
							<p role="status">서가 작품을 불러오는 중…</p>
						) : shelf.error ? (
							<Banner role="alert" status="error" title={shelf.error} />
						) : (
							shelf.value && (
								<>
									{!uncredited && (
										<section aria-label="시리즈" className="creator-section">
											<h3>
												시리즈{" "}
												<span className="creator-count-badge">
													{count(shelf.value.series.length)}
												</span>
											</h3>
											{shelf.value.series.length ? (
												<SeriesCards
													key={id}
													series={shelf.value.series}
													onSelect={(s) => {
														trigger.current =
															document.activeElement instanceof
															HTMLButtonElement
																? document.activeElement
																: null;
														change({
															selected: id,
															series: s.id,
															volumeOffset: 0,
														});
													}}
												/>
											) : (
												<p className="creator-empty">
													이 서가에 연결된 시리즈가 없습니다.
												</p>
											)}
										</section>
									)}
									<section aria-label={booksLabel} className="creator-section">
										<div className="creator-section-title">
											<h3>
												{booksLabel}{" "}
												<span className="creator-count-badge">
													{count(shelf.value.singles.total)}
												</span>
											</h3>
											{!uncredited && <small>등록된 시리즈가 없는 작품</small>}
										</div>
										{shelf.value.singles.total ? (
											<Books
												page={shelf.value.singles}
												onOpen={(fileId) => onLibrary(undefined, fileId)}
											/>
										) : (
											<p className="creator-empty">
												{uncredited
													? "작가 미상 작품이 없습니다."
													: "시리즈 밖에 등록된 작품이 없습니다."}
											</p>
										)}
										<BookPages
											page={shelf.value.singles}
											label={`${booksLabel} 페이지`}
											setOffset={(offset) => change({ selected: id, offset })}
										/>
									</section>
									{selected.kind === "artist" && (
										<Button
											label="작가 등록 작품 보기"
											size="sm"
											variant="ghost"
											onClick={() =>
												onLibrary({
													kind: "artist",
													id: selected.key,
													name: selected.name,
												})
											}
										/>
									)}
									{openSeries && (
										<SeriesVolumes
											series={openSeries}
											credit={seriesCredit(openSeries)}
											revision={revision}
											offset={view.volumeOffset}
											onOffset={(volumeOffset) => change({ volumeOffset })}
											onClose={() => {
												change({ series: "", volumeOffset: 0 });
												requestAnimationFrame(() => trigger.current?.focus());
											}}
											onLibrary={onLibrary}
										/>
									)}
								</>
							)
						)}
					</>
				)}
			</div>
		</section>
	);
}
