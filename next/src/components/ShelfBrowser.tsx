import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Icon } from "@astryxdesign/core/Icon";
import {
	type KeyboardEvent,
	type ReactNode,
	type Ref,
	useId,
	useMemo,
} from "react";
import type { GroupFilter } from "../lib/curation";
import type { ShelfWorks } from "../lib/shelf";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookThumbnail from "./BookThumbnail";
import "./shelf-browser.css";

interface Shelf extends ShelfWorks {
	label?: string;
	id: string;
	name: string;
}

const count = (value: number) => value.toLocaleString("ko-KR");
function ignoreThumbnailCompletion() {}

export default function ShelfBrowser({
	kind,
	title,
	search,
	items,
	selected,
	revision,
	error,
	status,
	actions,
	footer,
	listRef,
	onSelect,
	onGroup,
}: {
	kind: GroupFilter["kind"];
	title: string;
	search: ReactNode;
	items: Shelf[];
	selected: Shelf | undefined;
	revision: number;
	error: string;
	status?: string;
	actions?: ReactNode;
	footer?: ReactNode;
	listRef?: Ref<HTMLUListElement>;
	onSelect: (id: string) => void;
	onGroup: (group: GroupFilter, fileId?: string) => void;
}) {
	const previewId = useId();
	const queue = useMemo(() => new ThumbnailQueue(), []);
	const series = kind === "series";
	const listLabel = series ? "시리즈 목록" : "관심 작가 목록";

	function moveSelection(
		event: KeyboardEvent<HTMLButtonElement>,
		index: number,
	) {
		let next: number;
		switch (event.key) {
			case "ArrowUp":
				next = Math.max(0, index - 1);
				break;
			case "ArrowDown":
				next = Math.min(items.length - 1, index + 1);
				break;
			case "Home":
				next = 0;
				break;
			case "End":
				next = items.length - 1;
				break;
			default:
				return;
		}
		event.preventDefault();
		onSelect(items[next].id);
		event.currentTarget
			.closest("ul")
			?.querySelectorAll("button")
			[next]?.focus();
	}
	function openShelf(item: Shelf, fileId?: string) {
		onSelect(item.id);
		onGroup({ kind, id: item.id, name: item.name }, fileId);
	}

	return (
		<section
			className={
				series
					? "shelf-browser series-shelves"
					: "shelf-browser followed-artists"
			}
			aria-label={listLabel}
		>
			<Card className="shelf-directory" padding={0}>
				<div className="shelf-directory-header">
					<h2>{title}</h2>
					{search}
				</div>
				{error && <Banner role="alert" status="error" title={error} />}
				{status && (
					<p className="shelf-status" role="status">
						{status}
					</p>
				)}
				{items.length > 0 && (
					<>
						<div className="shelf-columns" aria-hidden="true">
							<span>{series ? "시리즈명" : "작가"}</span>
							<span>작품 수</span>
						</div>
						<ul
							ref={listRef}
							className="shelf-directory-list"
							aria-label={listLabel}
						>
							{items.map((item, index) => {
								const cover = item.previews.find((book) => book.canPreview);
								return (
									<li key={item.id}>
										<button
											type="button"
											className="shelf-entry"
											data-shelf-id={item.id}
											aria-pressed={item.id === selected?.id}
											aria-controls={previewId}
											tabIndex={item.id === selected?.id ? 0 : -1}
											onClick={() => onSelect(item.id)}
											onKeyDown={(event) => moveSelection(event, index)}
										>
											<span className="shelf-entry-cover" aria-hidden="true">
												{cover ? (
													<BookThumbnail
														key={`${revision}:${cover.fileId}`}
														fileId={cover.fileId}
														queue={queue}
														onFinished={ignoreThumbnailCompletion}
													/>
												) : (
													"—"
												)}
											</span>
											<span className="shelf-entry-name" title={item.name}>
												{item.label ?? item.name}
											</span>
											<span className="shelf-entry-count">
												<span className="sr-only">작품 </span>
												{count(item.workCount)}개
											</span>
										</button>
									</li>
								);
							})}
						</ul>
					</>
				)}
				{footer}
			</Card>
			<Card className="shelf-preview-panel" id={previewId} padding={0}>
				{selected && (
					<>
						<div className="shelf-preview-header">
							<h2 className="shelf-preview-title" title={selected.name}>
								{selected.label ?? selected.name} · 작품{" "}
								{count(selected.workCount)}개
							</h2>
							<div className="shelf-preview-actions">
								<Button
									label="전체 작품 보기"
									variant="secondary"
									size="sm"
									endContent={<Icon icon="chevronRight" />}
									isDisabled={selected.workCount === 0}
									onClick={() => openShelf(selected)}
								/>
								{actions}
							</div>
						</div>
						{selected.previews.length ? (
							<ul
								key={selected.id}
								className="shelf-work-grid"
								aria-label="작품 표지 미리보기"
							>
								{selected.previews.map((book) => (
									<li key={book.fileId}>
										<button
											type="button"
											className="shelf-work-card"
											title={book.title}
											onClick={() => openShelf(selected, book.fileId)}
										>
											<BookThumbnail
												key={`${revision}:${book.fileId}`}
												fileId={book.canPreview ? book.fileId : null}
												queue={queue}
												onFinished={ignoreThumbnailCompletion}
											/>
											<span className="shelf-work-title">{book.title}</span>
										</button>
									</li>
								))}
							</ul>
						) : (
							<p className="shelf-status" role="status">
								보관된 작품이 없습니다.
							</p>
						)}
					</>
				)}
			</Card>
		</section>
	);
}
