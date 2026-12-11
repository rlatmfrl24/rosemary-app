import { Button } from "@astryxdesign/core/Button";
import { Dialog } from "@astryxdesign/core/Dialog";
import {
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { displayPath } from "../lib/library";
import type { QuickFileDetails } from "../lib/quick-curation";
import QuickPageImage, {
	type PagePreviewState,
} from "./curation/QuickPageImage";

type ComparisonProps = {
	details: QuickFileDetails;
	pageIndex: number;
	differencesOnly: boolean;
	disabled: boolean;
	onPage: (index: number, differencesOnly: boolean) => void;
	onRetry: () => void;
	onReadability: (ready: boolean) => void;
};

export function editionLabels({ editions }: QuickFileDetails) {
	const newCount = editions.filter(
		({ book }) => book.collection === "new",
	).length;
	return editions.map(({ book }, i) =>
		newCount === 1
			? book.collection === "new"
				? "신작"
				: "기존본"
			: i === 0
				? "파일 A"
				: "파일 B",
	);
}

const changeLabels = {
	unchanged: "내용 일치",
	resolution: "해상도 차이",
	reencoded: "인코딩 차이",
	changed: "내용 차이",
	leftOnly: "왼쪽에만 있음",
	rightOnly: "오른쪽에만 있음",
};

export default function ReviewSessionComparison({
	details,
	pageIndex,
	differencesOnly,
	disabled,
	onPage,
	onRetry,
	onReadability,
}: ComparisonProps) {
	const { editions, diff } = details;
	const panel = useRef<HTMLElement>(null);
	useEffect(() => {
		panel.current?.focus({ preventScroll: true });
	}, []);
	const labels = editionLabels(details);
	const rows = diff?.rows ?? [];
	const [zoom, setZoom] = useState<{
		url: string;
		label: string;
		opener: HTMLButtonElement;
	} | null>(null);
	function closeZoom() {
		setZoom(null);
		const opener = zoom?.opener;
		requestAnimationFrame(() => {
			if (opener?.isConnected) opener.focus({ preventScroll: true });
		});
	}
	type Row = (typeof rows)[number];
	const moved = (row: Row) =>
		!!diff?.reordered &&
		!!row.left &&
		!!row.right &&
		row.left.number !== row.right.number;
	const isDifference = (row: Row) => row.change !== "unchanged" || moved(row);
	const differences = rows.filter(isDifference).length;
	const only = differencesOnly && differences > 0;
	const matchCount = rows.filter((row) => row.change === "unchanged").length;
	const differenceName = (row: Row) =>
		row.change === "leftOnly"
			? `${labels[0]}에만 있음`
			: row.change === "rightOnly"
				? `${labels[1]}에만 있음`
				: moved(row) && row.change === "unchanged"
					? "순서 차이"
					: changeLabels[row.change];
	const verdict = !diff?.complete
		? "비교 미완료"
		: details.identicalArchive
			? "압축 파일 일치"
			: diff.exact
				? "전체 페이지 일치"
				: diff.reordered
					? "페이지 순서 차이"
					: "페이지 차이";
	const evidenceCounts = [
		[matchCount, "일치", "쌍"],
		[
			rows.filter((row) => row.left && row.right && row.change !== "unchanged")
				.length,
			"변경",
			"쌍",
		],
		[diff?.leftOnly ?? 0, `${labels[0]}에만`, "쪽"],
		[diff?.rightOnly ?? 0, `${labels[1]}에만`, "쪽"],
	] as const;
	const counts = [
		rows.filter((row) => row.left).length,
		rows.filter((row) => row.right).length,
	];
	const visible = rows
		.map((row, index) => ({ row, index }))
		.filter(({ row }) => !only || isDifference(row));
	const position = Math.max(
		0,
		visible.findIndex((row) => row.index === pageIndex),
	);
	const selected = visible[position];
	const pages = [selected?.row.left ?? null, selected?.row.right ?? null];
	const [states, setStates] = useState<Record<string, PagePreviewState>>({});
	const onPageStatus = useCallback(
		(fileId: string, page: number, state: PagePreviewState) => {
			const key = JSON.stringify([fileId, page]);
			setStates((previous) =>
				previous[key] === state ? previous : { ...previous, [key]: state },
			);
		},
		[],
	);
	const failed = Object.entries(states)
		.filter(([, state]) => state === "failed")
		.map(([key]) => {
			const [fileId, number] = JSON.parse(key) as [string, number];
			const side = editions.findIndex(
				(edition) => edition.book.fileId === fileId,
			);
			const index = rows.findIndex(
				(row) => (side === 0 ? row.left : row.right)?.number === number,
			);
			return { key, side, number, index };
		});
	const readable =
		!!selected &&
		failed.length === 0 &&
		pages.every(
			(page, side) =>
				!page ||
				states[JSON.stringify([editions[side].book.fileId, page.number])] ===
					"ready",
		);
	useLayoutEffect(() => {
		onReadability(readable);
	}, [onReadability, readable]);
	function move(delta: number) {
		const next = visible[position + delta];
		if (next && !disabled) {
			panel.current?.focus({ preventScroll: true });
			onPage(next.index, only);
		}
	}
	return (
		<section
			className="session-comparison"
			ref={panel}
			tabIndex={-1}
			aria-label="페이지 비교"
			onKeyDown={(event) => {
				if (
					zoom ||
					event.altKey ||
					event.metaKey ||
					event.ctrlKey ||
					event.shiftKey
				)
					return;
				if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
					event.preventDefault();
					move(event.key === "ArrowLeft" ? -1 : 1);
				}
			}}
		>
			<div className="comparison-verdict" data-complete={!!diff?.complete}>
				<strong>{verdict}</strong>
				<div>
					{evidenceCounts.map(
						([count, name, unit]) =>
							count > 0 && (
								<span key={name}>
									{name}{" "}
									<b>
										{count}
										{unit}
									</b>
								</span>
							),
					)}
				</div>
			</div>
			<div className="session-page-tools">
				<div className="session-actions">
					<Button
						label="이전"
						aria-label="이전 페이지 쌍"
						size="sm"
						variant="secondary"
						isDisabled={disabled || position <= 0}
						onClick={() => move(-1)}
					/>
					<span aria-live="polite">
						{visible.length
							? `${position + 1} / ${visible.length}쌍`
							: "비교할 페이지 쌍 없음"}
					</span>
					<Button
						label="다음"
						aria-label="다음 페이지 쌍"
						size="sm"
						variant="secondary"
						isDisabled={disabled || position + 1 >= visible.length}
						onClick={() => move(1)}
					/>
				</div>
				{selected && (
					<span className="session-page-change">
						{differenceName(selected.row)}
					</span>
				)}
				<label>
					<input
						type="checkbox"
						checked={only}
						disabled={disabled || !differences}
						onChange={(event) => {
							const only = event.currentTarget.checked;
							const target =
								only && rows[pageIndex] && !isDifference(rows[pageIndex])
									? rows.findIndex(isDifference)
									: pageIndex;
							onPage(Math.max(0, target), only);
						}}
					/>
					차이만 보기
				</label>
			</div>
			<div className="session-pair">
				{editions.map(({ book, path, storageProblem }, i) => (
					<section className="session-edition" key={book.fileId}>
						<header>
							<small className="edition-role">{labels[i]}</small>
							<h3>{displayPath(path).split(/[\\/]/).pop() || book.title}</h3>
							<span>
								{pages[i]
									? `${pages[i].number} / ${counts[i]}쪽`
									: counts[i]
										? `대응 쪽 없음 · ${counts[i]}쪽`
										: "쪽수 미확인"}
							</span>
						</header>
						<QuickPageImage
							fileId={book.fileId}
							page={pages[i]}
							onPageStatus={onPageStatus}
							onZoom={(url, opener) =>
								setZoom({
									url,
									opener,
									label:
										labels[i] +
										" · " +
										(displayPath(path).split(/[\\/]/).pop() || book.title) +
										" · " +
										pages[i]?.number +
										"쪽",
								})
							}
							label={`${book.title} ${pages[i]?.number ?? ""}쪽`}
						/>
						{storageProblem && <small role="status">{storageProblem}</small>}
					</section>
				))}
			</div>
			{failed.map(({ key, side, number, index }) => (
				<div className="session-notice" role="status" key={key}>
					<span>
						{labels[side]} {number}쪽 미리보기 실패
					</span>
					{selected?.index !== index && index >= 0 && (
						<Button
							label="해당 페이지로"
							size="sm"
							variant="secondary"
							isDisabled={disabled}
							onClick={() => onPage(index, false)}
						/>
					)}
				</div>
			))}
			<details className="session-file-info">
				<summary>파일 정보</summary>
				<dl>
					{editions.map(({ book, path, size }, i) => (
						<div key={book.fileId}>
							<dt>{labels[i]}</dt>
							<dd>
								{displayPath(path)}
								{size != null && <small>{size.toLocaleString()} B</small>}
							</dd>
						</div>
					))}
				</dl>
			</details>
			{zoom && (
				<Dialog
					className="review-page-zoom"
					isOpen={true}
					onOpenChange={(open) => {
						if (!open) closeZoom();
					}}
					aria-label="페이지 확대"
					width={960}
					maxHeight="92dvh"
					padding={3}
				>
					<header>
						<strong>{zoom.label}</strong>
						<Button
							label="닫기"
							size="sm"
							variant="secondary"
							onClick={closeZoom}
						/>
					</header>
					<img src={zoom.url} alt={zoom.label} />
				</Dialog>
			)}
			{!diff?.complete && (
				<div className="session-notice" role="status">
					<span>
						{details.comparisonIssue ??
							"페이지 비교가 불완전하여 삭제를 예약할 수 없습니다."}
					</span>
					<Button
						label="다시 비교"
						size="sm"
						variant="secondary"
						isDisabled={disabled}
						onClick={onRetry}
					/>
				</div>
			)}
		</section>
	);
}
