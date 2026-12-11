import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Icon } from "@astryxdesign/core/Icon";
import { type KeyboardEventHandler, useEffect, useRef } from "react";
import type { BookCardItem } from "../lib/catalog-browse";
import { canDeleteNewArchive } from "../lib/review";
import type { ThumbnailQueue } from "../lib/thumbnail-queue";
import type { ReviewTagTools } from "./BookDetail";
import ReviewTags from "./ReviewTags";
import ScreeningCover from "./ScreeningCover";

interface Props {
	item: BookCardItem;
	selected: boolean;
	artistPlanned: boolean;
	compact: boolean;
	doubleClickTimeMs: number;
	showCover: boolean;
	covers: ThumbnailQueue;
	tagTools: ReviewTagTools;
	onSelect: () => void;
	onDetails: (tags?: boolean) => void;
	onOpen: () => void;
	onKeyDown: KeyboardEventHandler<HTMLButtonElement>;
}

export default function ScreeningCard({
	item,
	selected,
	artistPlanned,
	compact,
	doubleClickTimeMs,
	showCover,
	covers,
	tagTools,
	onSelect,
	onDetails,
	onOpen,
	onKeyDown,
}: Props) {
	const tabStop = selected ? 0 : -1;
	const detailsTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
		undefined,
	);
	useEffect(() => {
		if (compact) return () => clearTimeout(detailsTimer.current);
	}, [compact]);
	return (
		<li>
			<Card
				className="screening-card"
				padding={3}
				data-cover={showCover}
				data-selected={selected}
				onFocusCapture={onSelect}
			>
				{showCover && <ScreeningCover fileId={item.fileId} queue={covers} />}
				<div className="screening-card-content">
					<button
						type="button"
						className="screening-work book-row"
						value={item.fileId}
						aria-label={item.title}
						aria-pressed={selected}
						aria-controls="screening-inspector"
						aria-haspopup={compact ? "dialog" : undefined}
						aria-keyshortcuts={
							canDeleteNewArchive(item)
								? "Enter Delete Shift+Delete"
								: "Enter Delete"
						}
						tabIndex={tabStop}
						onClick={(e) => {
							onSelect();
							e.currentTarget.focus({ preventScroll: true });
							if (!compact) return;
							clearTimeout(detailsTimer.current);
							if (
								e.detail === 0 ||
								(e.nativeEvent instanceof PointerEvent &&
									e.nativeEvent.pointerType === "touch")
							) {
								onDetails();
							} else if (e.detail === 1) {
								// Leave the card available to receive the second click.
								detailsTimer.current = setTimeout(onDetails, doubleClickTimeMs);
							}
						}}
						onBlur={() => clearTimeout(detailsTimer.current)}
						onDoubleClick={() => {
							clearTimeout(detailsTimer.current);
							onOpen();
						}}
						onKeyDown={onKeyDown}
					>
						<strong>{item.title}</strong>
						<span className="screening-artist">
							{item.artists.join(", ") || "작가 미상"}
						</span>
						<span className="screening-file-meta">
							<Badge label={item.format.toUpperCase()} />
							{!!item.preferredArtists?.length && (
								<Badge
									label={artistPlanned ? "작가 보관 예정" : "선호 작가"}
									variant="success"
								/>
							)}
							{(item.recommendation?.score ?? 0) > 0 && (
								<span>
									추천 {item.recommendation?.score.toLocaleString()}점
								</span>
							)}
						</span>
					</button>
					{!!item.tags?.length && (
						<ReviewTags
							tags={item.tags}
							{...tagTools}
							preview={{
								limit: 3,
								tabIndex: tabStop,
								onMore: () => onDetails(true),
							}}
						/>
					)}
					<div className="screening-card-actions">
						<Button
							className="screening-details"
							label="작품 정보"
							aria-label={`${item.title} 작품 정보`}
							aria-controls="screening-inspector"
							aria-haspopup={compact ? "dialog" : undefined}
							size="sm"
							variant="ghost"
							icon={<Icon icon="info" size="sm" />}
							tabIndex={tabStop}
							onClick={() => onDetails()}
						/>
					</div>
				</div>
			</Card>
		</li>
	);
}
