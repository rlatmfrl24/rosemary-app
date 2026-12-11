import { Badge } from "@astryxdesign/core/Badge";
import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { RadioList, RadioListItem } from "@astryxdesign/core/RadioList";
import { Switch } from "@astryxdesign/core/Switch";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	TableRow,
} from "@astryxdesign/core/Table";
import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import { collectionLabels } from "../../lib/library";
import type { QuickAction, QuickFileDetails } from "../../lib/quick-curation";
import QuickPageImage, { pageResolution } from "./QuickPageImage";
import "./revision-comparison.css";

type PageChange = NonNullable<
	QuickFileDetails["diff"]
>["rows"][number]["change"];

function ChangedRegions({
	before,
	after,
}: {
	before: HTMLImageElement;
	after: HTMLImageElement;
}) {
	const canvas = useRef<HTMLCanvasElement>(null);
	const [status, setStatus] = useState("변경 영역을 확인하는 중…");
	useEffect(() => {
		let active = true;
		async function compare() {
			await Promise.all([before.decode(), after.decode()]);
			if (
				!active ||
				!canvas.current ||
				!before.isConnected ||
				!after.isConnected
			)
				return;
			const sample = document.createElement("canvas");
			// Use page coordinates, independent of the preview pane's size and letterboxing.
			sample.width = after.naturalWidth;
			sample.height = after.naturalHeight;
			const context = sample.getContext("2d", { willReadFrequently: true });
			const overlay = canvas.current;
			overlay.width = sample.width;
			overlay.height = sample.height;
			const target = overlay.getContext("2d");
			if (!context || !target) throw new Error();
			const read = (page: HTMLImageElement) => {
				context.clearRect(0, 0, sample.width, sample.height);
				context.drawImage(page, 0, 0, sample.width, sample.height);
				return context.getImageData(0, 0, sample.width, sample.height);
			};
			const old = read(before).data;
			const mask = read(after);
			const pixels = mask.data;
			let found = false;
			for (let i = 0; i < pixels.length; i += 4) {
				const alpha = pixels[i + 3];
				const oldAlpha = old[i + 3];
				// Ignore minor encoding noise and color hidden by transparency.
				const changed =
					Math.abs(alpha - oldAlpha) > 16 ||
					Math.abs(pixels[i] * alpha - old[i] * oldAlpha) > 16 * 255 ||
					Math.abs(pixels[i + 1] * alpha - old[i + 1] * oldAlpha) > 16 * 255 ||
					Math.abs(pixels[i + 2] * alpha - old[i + 2] * oldAlpha) > 16 * 255;
				pixels[i] = 255;
				pixels[i + 1] = 40;
				pixels[i + 2] = 112;
				pixels[i + 3] = changed ? 160 : 0;
				found ||= changed;
			}
			target.putImageData(mask, 0, 0);
			setStatus(
				found
					? "분홍색은 미리보기에서 색 차이가 큰 부분입니다."
					: "미리보기에서 뚜렷한 색 차이가 없습니다.",
			);
		}
		void compare().catch(() => {
			if (active) setStatus("이 페이지 쌍의 변경 영역을 표시할 수 없습니다.");
		});
		return () => {
			active = false;
		};
	}, [before, after]);
	return (
		<>
			<canvas
				ref={canvas}
				className="revision-highlight"
				role="img"
				aria-label="두 페이지의 색 차이 위치"
			/>
			<small className="revision-highlight-note" role="status">
				{status}
			</small>
		</>
	);
}

export default function RevisionComparison({
	details,
	canHold,
	disabled,
	onDuplicate,
	onRetry,
	submit,
}: {
	details: QuickFileDetails;
	canHold: boolean;
	disabled: boolean;
	onDuplicate?: () => void;
	onRetry: () => void;
	submit: (action: QuickAction) => void;
}) {
	const { editions, diff, identicalArchive, suggestedKeeper } = details;
	const exact = identicalArchive || diff?.exact === true;
	const needsRecheck = !exact && diff?.complete !== true;
	const left = editions[0];
	const right = editions[1];
	const hasNewEdition =
		left.book.collection !== "new" && right.book.collection === "new";
	const labels = hasNewEdition ? ["기존판", "새 판본"] : ["판본 A", "판본 B"];
	const rows = diff?.rows ?? [];
	const firstDifference = rows.findIndex((row) => row.change !== "unchanged");
	const [differenceOnly, setDifferenceOnly] = useState(firstDifference >= 0);
	const [selectedIndex, setSelectedIndex] = useState(
		Math.max(0, firstDifference),
	);
	const [focusIndex, setFocusIndex] = useState(selectedIndex);
	const [manual, setManual] = useState(false);
	const [manualNumbers, setManualNumbers] = useState([1, 1]);
	const [highlight, setHighlight] = useState(true);
	const [before, setBefore] = useState<HTMLImageElement | null>(null);
	const [after, setAfter] = useState<HTMLImageElement | null>(null);
	const [choosing, setChoosing] = useState(false);
	const [keeperId, setKeeperId] = useState("");
	const table = useRef<HTMLTableElement>(null);
	const choice = useRef<HTMLElement>(null);
	const chooseButton = useRef<HTMLButtonElement>(null);
	const choiceId = useId();

	const row = rows[selectedIndex];
	const visibleRows = rows
		.map((row, index) => ({ row, index }))
		.filter(({ row }) => !differenceOnly || row.change !== "unchanged");
	const sides = [row?.left ?? null, row?.right ?? null];
	const pageLists = [
		rows.flatMap((r) => (r.left ? [r.left] : [])),
		rows.flatMap((r) => (r.right ? [r.right] : [])),
	];
	const shown = manual
		? pageLists.map(
				(pages, i) => pages.find((p) => p.number === manualNumbers[i]) ?? null,
			)
		: sides;
	const [a, b] = shown;
	const leftWidth = a?.width ?? 0;
	const leftHeight = a?.height ?? 0;
	const rightWidth = b?.width ?? 0;
	const rightHeight = b?.height ?? 0;
	const dimensionsKnown =
		leftWidth > 0 && leftHeight > 0 && rightWidth > 0 && rightHeight > 0;
	const incompatible =
		dimensionsKnown && leftWidth * rightHeight !== rightWidth * leftHeight;
	const canHighlight = Boolean(
		dimensionsKnown && !incompatible && before && after,
	);
	const delta =
		dimensionsKnown && (leftWidth !== rightWidth || leftHeight !== rightHeight)
			? [rightWidth - leftWidth, rightHeight - leftHeight]
			: null;
	const signed = (n: number) =>
		n.toLocaleString("ko-KR", { signDisplay: "exceptZero" });
	const counts = [
		rows.length - (diff?.rightOnly ?? 0),
		rows.length - (diff?.leftOnly ?? 0),
	];
	const suggested = editions.find(
		(item) => item.book.fileId === suggestedKeeper,
	);
	const keeper = editions.find((item) => item.book.fileId === keeperId);
	const planned = choosing ? keeper : suggested;
	const excluded = planned && editions.find((item) => item !== planned);
	const allowChoice =
		!exact &&
		diff?.complete === true &&
		editions.some((item) => item.finalPath);
	const notes = diff
		? [
				diff.leftOnly ? `${labels[0]}에만 ${diff.leftOnly}쪽` : null,
				diff.rightOnly ? `${labels[1]}에만 ${diff.rightOnly}쪽` : null,
				diff.changed ? `내용 확인 ${diff.changed}쌍` : null,
				diff.reordered ? "순서 차이 감지" : null,
			].filter(Boolean)
		: [];
	const directional = hasNewEdition && !diff?.reordered;
	const changeLabels: Record<PageChange, string> = {
		unchanged: "내용 일치",
		resolution: "해상도 차이",
		reencoded: "인코딩 차이",
		changed: diff?.complete ? "내용 변경" : "내용 확인 필요",
		leftOnly: directional ? "새 판본에서 빠짐" : `${labels[0]}에만 있음`,
		rightOnly: directional ? "새 판본에 추가" : `${labels[1]}에만 있음`,
	};

	function select(index: number) {
		setSelectedIndex(index);
		setFocusIndex(index);
		setManual(false);
	}

	function filterDifferences(value: boolean) {
		setDifferenceOnly(value);
		select(
			value && row?.change === "unchanged" ? firstDifference : selectedIndex,
		);
	}

	function moveFocus(
		event: KeyboardEvent<HTMLButtonElement>,
		position: number,
	) {
		if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
		event.preventDefault();
		const next = visibleRows[position + (event.key === "ArrowUp" ? -1 : 1)];
		if (next) {
			table.current
				?.querySelector<HTMLButtonElement>(`[data-page-row="${next.index}"]`)
				?.focus();
		}
	}

	function changeChoosing(value: boolean) {
		setChoosing(value);
		setKeeperId("");
		requestAnimationFrame(() => {
			if (value) {
				choice.current
					?.querySelector<HTMLInputElement>('input[type="radio"]:enabled')
					?.focus();
			} else chooseButton.current?.focus();
		});
	}

	const recommendation = suggested
		? diff && diff.leftOnly + diff.rightOnly
			? `${Math.min(...counts)}쪽 순서 유지 · ${diff.leftOnly + diff.rightOnly}쪽 추가`
			: "대응하는 쪽의 해상도가 일관되게 높습니다."
		: null;

	return (
		<section className="revision-comparison" aria-label="두 판본 비교">
			<header className="revision-summary">
				<div className="revision-editions">
					{editions.map(({ book }, index) => (
						<div key={book.fileId} className="revision-edition-info">
							<div>
								<span>{labels[index]}</span>
								<h3>{book.title}</h3>
							</div>
							<p>
								{collectionLabels[book.collection] ?? book.collection}
								{diff &&
									` · ${diff.complete ? "" : "확인된 "}${counts[index]}쪽`}
							</p>
						</div>
					))}
				</div>
				{notes.length > 0 && (
					<p className="quick-diff-summary">{notes.join(" · ")}</p>
				)}
			</header>
			{exact ? (
				<Banner
					title={
						identicalArchive
							? "두 압축 파일의 내용이 같습니다."
							: "두 판본의 이미지 내용과 순서가 모두 같습니다."
					}
					status="info"
				/>
			) : (
				needsRecheck && (
					<Banner
						title={
							details.comparisonIssue ??
							(diff
								? "읽을 수 없는 쪽이나 압축 항목이 있습니다."
								: "이 압축 형식의 페이지를 비교할 수 없습니다.")
						}
						status="warning"
					/>
				)
			)}
			{row && (
				<div className="revision-grid">
					<section className="revision-diff" aria-label="페이지 차이">
						<header>
							<h3>페이지 차이</h3>
							<Switch
								label="차이만 보기"
								size="sm"
								value={differenceOnly}
								isDisabled={firstDifference < 0}
								onChange={filterDifferences}
							/>
						</header>
						<div className="revision-table-scroll">
							<Table
								ref={table}
								className="revision-diff-table"
								aria-label="페이지 차이"
								density="compact"
								hasHover
							>
								<TableHeader>
									<TableRow>
										<TableHeaderCell scope="col">{labels[0]}</TableHeaderCell>
										<TableHeaderCell scope="col">{labels[1]}</TableHeaderCell>
										<TableHeaderCell scope="col">확인할 내용</TableHeaderCell>
									</TableRow>
								</TableHeader>
								<TableBody>
									{visibleRows.map(({ row: item, index }, position) => (
										<TableRow
											key={index}
											data-selected={index === selectedIndex}
										>
											{[item.left, item.right].map((entry, index) => (
												<TableCell key={labels[index]}>
													{entry ? `${entry.number}쪽` : "—"}
													{entry && item.change === "resolution" && (
														<small>{pageResolution(entry)}</small>
													)}
												</TableCell>
											))}
											<TableCell>
												<Button
													className="revision-row-button"
													data-page-row={index}
													label={changeLabels[item.change]}
													aria-label={`${labels[0]} ${item.left ? `${item.left.number}쪽` : "없음"} · ${labels[1]} ${item.right ? `${item.right.number}쪽` : "없음"} · ${changeLabels[item.change]}`}
													aria-pressed={index === selectedIndex}
													tabIndex={focusIndex === index ? 0 : -1}
													size="sm"
													variant="ghost"
													onFocus={() => setFocusIndex(index)}
													onKeyDown={(event) => moveFocus(event, position)}
													onClick={() => select(index)}
												/>
											</TableCell>
										</TableRow>
									))}
								</TableBody>
							</Table>
						</div>
					</section>
					<section className="revision-preview" aria-label="양쪽 페이지 비교">
						<header>
							<h3>양쪽 페이지 비교</h3>
							<Switch
								label="변경 영역 표시"
								size="sm"
								value={highlight && canHighlight}
								isDisabled={!canHighlight}
								onChange={setHighlight}
							/>
							<Switch
								label="페이지 직접 선택"
								size="sm"
								value={manual}
								onChange={(on) => {
									if (on) setManualNumbers(sides.map((p) => p?.number ?? 1));
									setManual(on);
								}}
							/>
						</header>
						<div className="revision-page-pair">
							{editions.map(({ book }, i) => (
								<div key={book.fileId}>
									<strong>
										{labels[i]} {shown[i] ? `${shown[i].number}쪽` : ""}
									</strong>
									{manual && (
										<label>
											{labels[i]} 페이지
											<select
												value={manualNumbers[i]}
												onChange={(e) =>
													setManualNumbers(
														manualNumbers.map((n, j) =>
															j === i ? Number(e.target.value) : n,
														),
													)
												}
											>
												{pageLists[i].map((p) => (
													<option key={p.number} value={p.number}>
														{p.number}쪽
													</option>
												))}
											</select>
										</label>
									)}
									<QuickPageImage
										fileId={book.fileId}
										page={shown[i]}
										label={`${labels[i]} ${shown[i]?.number}쪽 미리보기`}
										imageRef={i === 0 ? setBefore : setAfter}
									>
										{i === 1 &&
											highlight &&
											canHighlight &&
											before &&
											after && (
												<ChangedRegions
													key={`${before.src}|${after.src}`}
													before={before}
													after={after}
												/>
											)}
									</QuickPageImage>
								</div>
							))}
						</div>
						{incompatible && (
							<p className="revision-highlight-note">
								두 페이지의 가로세로 비율이 달라 변경 영역을 겹쳐 표시할 수
								없습니다.
							</p>
						)}
						{delta && (
							<p>
								{labels[0]} 대비 {labels[1]} · 가로 {signed(delta[0])}px · 세로{" "}
								{signed(delta[1])}px
							</p>
						)}
					</section>
				</div>
			)}
			<footer className="revision-action-panel">
				{!exact && !needsRecheck && (
					<div className="revision-recommendation">
						<Badge
							variant={recommendation ? "success" : "neutral"}
							label={
								recommendation
									? `${suggested === left ? labels[0] : labels[1]} 추천`
									: "직접 확인"
							}
						/>
						{recommendation && <p>{recommendation}</p>}
					</div>
				)}
				{choosing && (
					<section ref={choice} id={choiceId} className="revision-choices">
						<RadioList
							label="남길 판본"
							size="sm"
							value={keeperId}
							onChange={setKeeperId}
							isDisabled={disabled}
						>
							{editions.map((edition, index) => (
								<RadioListItem
									key={edition.book.fileId}
									value={edition.book.fileId}
									label={`${labels[index]} · ${edition.book.title}`}
									description={edition.storageProblem ?? undefined}
									isDisabled={!edition.finalPath}
								/>
							))}
						</RadioList>
					</section>
				)}
				{planned?.finalPath && excluded && (
					<dl className="revision-paths">
						<div>
							<dt>{choosing ? "남길 파일 경로" : "추천 보관 경로"}</dt>
							<dd>{planned.finalPath}</dd>
						</div>
						<div>
							<dt>
								{choosing
									? "휴지통으로 옮길 파일"
									: "교체 시 휴지통으로 옮길 파일"}
							</dt>
							<dd>{excluded.path}</dd>
						</div>
					</dl>
				)}
				<div className="quick-actions revision-actions">
					{needsRecheck && !disabled && (
						<Button label="다시 비교" variant="secondary" onClick={onRetry} />
					)}
					{onDuplicate && (
						<Button
							label="중복으로 비교"
							variant="primary"
							isDisabled={disabled}
							onClick={onDuplicate}
						/>
					)}
					{allowChoice &&
						(choosing ? (
							<>
								<Button
									label="적용 승인"
									variant="primary"
									isDisabled={disabled || !keeper?.finalPath}
									onClick={() => {
										if (keeper?.finalPath)
											submit({ type: "keep", fileId: keeper.book.fileId });
									}}
								/>
								<Button
									label="선택 취소"
									variant="secondary"
									isDisabled={disabled}
									onClick={() => changeChoosing(false)}
								/>
							</>
						) : (
							<Button
								ref={chooseButton}
								label="남길 판본 선택"
								variant="primary"
								isDisabled={disabled}
								onClick={() => changeChoosing(true)}
							/>
						))}
					<Button
						label="서로 다른 작품으로 유지"
						variant="secondary"
						isDisabled={disabled}
						onClick={() => submit({ type: "keepSeparate" })}
					/>
					{canHold && !onDuplicate && (
						<Button
							label="보류"
							variant="secondary"
							isDisabled={disabled}
							onClick={() => submit({ type: "hold" })}
						/>
					)}
				</div>
			</footer>
		</section>
	);
}
