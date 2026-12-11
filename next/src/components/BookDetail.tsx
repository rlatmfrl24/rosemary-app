import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Icon } from "@astryxdesign/core/Icon";
import { IconButton } from "@astryxdesign/core/IconButton";
import { Tooltip } from "@astryxdesign/core/Tooltip";
import { useRef, useState } from "react";
import type { useLibrary } from "../app/useLibrary";
import type { IntakeSettings } from "../lib/intake";
import {
	type CatalogEntry,
	type CatalogItem,
	collectionLabels,
	displayPath,
	stateLabels,
} from "../lib/library";
import {
	type QuickCandidate,
	type QuickKind,
	quickButtonLabels,
} from "../lib/quick-curation";
import {
	type ReadingRecommendation,
	readingReasonLabels,
} from "../lib/reading";
import { canDeleteNewArchive } from "../lib/review";
import type { TagPreference } from "../lib/review-tags";
import {
	canManageStoredArchive,
	type StoredArchiveAction,
} from "../lib/stored-trash";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookOrganization, { type OrganizationView } from "./BookOrganization";
import BookThumbnail from "./BookThumbnail";
import PersonalControls from "./PersonalControls";
import ReviewTags from "./ReviewTags";

export interface ReviewTagTools {
	settings: IntakeSettings | null;
	onUpdate: (tag: string, preference: TagPreference) => Promise<void>;
	disabled: boolean;
}

function ReviewRecommendation({ score, reasons }: ReadingRecommendation) {
	return (
		<div className="review-recommendation">
			<span className="review-score">
				추천 점수 <strong>{score.toLocaleString()}점</strong>
			</span>
			<Tooltip
				focusTrigger="always"
				touchTrigger="tap"
				content={
					<div className="review-reasons-tooltip">
						<header className="review-reasons-heading">
							<strong>추천 점수</strong>
							<strong className="review-reasons-total">
								{score.toLocaleString()}점
							</strong>
						</header>
						{reasons.length > 0 ? (
							<dl>
								{reasons.map((reason) => (
									<div key={`${reason.kind}:${reason.value}`}>
										<dt>
											<span className="review-reason-kind">
												{readingReasonLabels[reason.kind]}
											</span>
											<strong className="review-reason-value">
												{reason.value}
											</strong>
											{reason.works > 0 && (
												<small>보관 {reason.works.toLocaleString()}작품</small>
											)}
										</dt>
										<dd>+{reason.points.toLocaleString()}점</dd>
									</div>
								))}
							</dl>
						) : (
							<span>일치하는 선호 근거 없음</span>
						)}
					</div>
				}
			>
				<IconButton
					label="추천 근거"
					variant="ghost"
					size="sm"
					icon={<Icon icon="info" size="sm" color="secondary" />}
				/>
			</Tooltip>
		</div>
	);
}

function ReviewFileInfo({
	path,
	sources,
}: Pick<CatalogEntry, "path" | "sources">) {
	const fullPath = displayPath(path);
	return (
		<details className="review-file-info">
			<summary>파일·출처 정보</summary>
			<dl>
				<dt>파일명</dt>
				<dd>{fullPath.split(/[\\/]/).at(-1) || fullPath}</dd>
				<dt>전체 경로</dt>
				<dd className="detail-path">{fullPath}</dd>
				{sources.map((source) => (
					<SourceTitles
						key={`${source.provider}:${source.nativeId}`}
						source={source}
					/>
				))}
			</dl>
		</details>
	);
}

function SourceTitles({ source }: { source: CatalogEntry["sources"][number] }) {
	return (
		<>
			{source.originalTitle && (
				<>
					<dt>수집 원제</dt>
					<dd>{source.originalTitle}</dd>
				</>
			)}
			{source.japaneseTitle && (
				<>
					<dt>일본어 제목</dt>
					<dd>{source.japaneseTitle}</dd>
				</>
			)}
		</>
	);
}

function ignoreCoverCompletion() {}

export default function BookDetail({
	model,
	reviewActions,
	showCover = false,
	tagTools,
	quickTools,
	findMetadata,
	screening = false,
	artistDestination,
}: {
	model: ReturnType<typeof useLibrary>;
	showCover?: boolean;
	screening?: boolean;
	artistDestination?: {
		planned: boolean;
		disabled: boolean;
		toggle: () => void;
	};
	reviewActions?: {
		busy: boolean;
		hide: (fileId: string) => void;
		requestDeletion: (
			item: Pick<CatalogItem, "fileId" | "title">,
			action?: StoredArchiveAction,
		) => void;
	};
	tagTools?: ReviewTagTools;
	findMetadata?: (
		fileId: string,
		opener: HTMLButtonElement,
	) => Promise<boolean>;
	quickTools?: {
		candidates: QuickCandidate[];
		onOpen: (
			candidates: QuickCandidate[],
			anchor: string,
			opener: HTMLButtonElement,
		) => void;
	};
}) {
	const {
		revision,
		onReviewed,
		reading,
		page,
		selected,
		opening,
		detailRecommendation,
		open,
	} = model;
	const detail = model.detail?.fileId === selected ? model.detail : null;
	const [coverQueue] = useState(() => new ThumbnailQueue());
	const [organizationDialog, setOrganizationDialog] = useState<{
		fileId: string;
		view: OrganizationView;
	} | null>(null);
	const organizationButton = useRef<HTMLButtonElement>(null);
	const organizationOpener = useRef<HTMLButtonElement>(null);
	function openOrganization(view: OrganizationView, opener: HTMLButtonElement) {
		if (!detail || (screening && view.tab !== "artists")) return;
		organizationOpener.current = opener;
		setOrganizationDialog({ fileId: detail.fileId, view });
	}
	function restoreOrganizationFocus() {
		if (organizationOpener.current?.isConnected === false) {
			organizationButton.current?.focus({ preventScroll: true });
		}
		organizationOpener.current = null;
	}
	const quickKinds = (Object.keys(quickButtonLabels) as QuickKind[]).filter(
		(kind) =>
			quickTools?.candidates.some((candidate) => candidate.kind === kind),
	);
	function openQuickKind(kind: QuickKind, opener: HTMLButtonElement) {
		const candidates = quickTools?.candidates.filter(
			(candidate) => candidate.kind === kind,
		);
		if (!detail || !quickTools || !candidates?.length) return false;
		quickTools.onOpen(candidates, detail.fileId, opener);
		return true;
	}
	const viewerAction = detail && (
		<Button
			label="반디뷰로 열기"
			size="sm"
			variant="primary"
			isDisabled={
				opening || reviewActions?.busy || detail.fileState !== "available"
			}
			onClick={() => void open(detail.fileId)}
		/>
	);
	const personalControls = detail && (
		<PersonalControls
			key={`personal:${detail.fileId}`}
			fileId={detail.fileId}
			revision={revision}
			onChanged={onReviewed}
			reviewHeader={detail}
			missingArtistAction={
				<Button
					label="파일명에서 작가 찾기"
					size="sm"
					variant="ghost"
					aria-haspopup="dialog"
					isDisabled={reviewActions?.busy}
					onClick={async (e) => {
						const opener = e.currentTarget;
						if (openQuickKind("metadata", opener)) return;
						if (findMetadata && (await findMetadata(detail.fileId, opener)))
							return;
						if (opener.isConnected)
							openOrganization({ tab: "artists", fromFilename: true }, opener);
					}}
				/>
			}
		/>
	);
	const reviewTags = detail && tagTools && (
		<ReviewTags
			key={detail.fileId}
			tags={detail.tags}
			{...tagTools}
			disabled={tagTools.disabled || Boolean(reviewActions?.busy)}
		/>
	);
	const organization = detail && (
		<BookOrganization
			key={`organization:${detail.fileId}`}
			fileId={detail.fileId}
			revision={revision}
			onChanged={onReviewed}
			review={{
				artistsOnly: screening,
				title: detail.title,
				disabled: Boolean(reviewActions?.busy),
				view:
					organizationDialog?.fileId === detail.fileId
						? organizationDialog.view
						: null,
				onOpen: openOrganization,
				onDismiss: () => setOrganizationDialog(null),
				onClosed: restoreOrganizationFocus,
				onRelation: (fileIds, opener) => {
					const candidates = quickTools?.candidates.filter((candidate) =>
						candidate.books.some((book) => fileIds.includes(book.fileId)),
					);
					if (!quickTools || !candidates?.length) return false;
					quickTools.onOpen(candidates, detail.fileId, opener);
					return true;
				},
			}}
		>
			{!screening && reviewTags}
			{reading &&
				page?.focused?.fileId === detail.fileId &&
				!page.items.some((i) => i.fileId === detail.fileId) && (
					<small>선택 작품은 아직 목록에 불러오지 않았습니다.</small>
				)}
		</BookOrganization>
	);
	const storedShortcuts = !reading && detail && canManageStoredArchive(detail);
	return (
		<Card
			className="book-detail reading-book-detail"
			role="complementary"
			aria-label="선택한 작품 상세"
			aria-keyshortcuts={storedShortcuts ? "Delete Shift+Delete" : undefined}
			onKeyDown={(event) => {
				if (
					!storedShortcuts ||
					!reviewActions ||
					reviewActions.busy ||
					event.key !== "Delete" ||
					event.repeat ||
					event.ctrlKey ||
					event.metaKey ||
					event.altKey ||
					event.nativeEvent.isComposing ||
					!(event.target instanceof Element) ||
					!event.currentTarget.contains(event.target) ||
					event.target.closest("input,textarea,select,[contenteditable]")
				)
					return;
				event.preventDefault();
				reviewActions.requestDeletion(
					detail,
					event.shiftKey ? "purge" : "trash",
				);
			}}
		>
			{detail ? (
				<>
					<div
						className="book-detail-overview"
						data-cover={showCover || undefined}
					>
						{showCover && (
							<BookThumbnail
								key={`${detail.fileId}:${revision}:${detail.fileState}`}
								fileId={
									detail.fileState === "available" &&
									["zip", "cbz"].includes(detail.format.toLowerCase())
										? detail.fileId
										: null
								}
								queue={coverQueue}
								onFinished={ignoreCoverCompletion}
							/>
						)}
						<div className="book-detail-overview-copy">
							{detail.sources.length > 0 && (
								<ul className="review-work-codes" aria-label="작품 코드">
									{detail.sources.map((source) => (
										<li key={`${source.provider}:${source.nativeId}`}>
											{source.provider} · <code>{source.nativeId}</code>
										</li>
									))}
								</ul>
							)}
							{personalControls}
							<div className="reading-file-meta">
								{!reading && (
									<Badge
										label={
											collectionLabels[detail.collection] ?? detail.collection
										}
									/>
								)}
								<Badge label={detail.format.toUpperCase()} />
								<Badge
									label={stateLabels[detail.fileState] ?? detail.fileState}
									variant={
										detail.fileState === "available" ? "success" : "warning"
									}
								/>
								{detailRecommendation && (
									<ReviewRecommendation {...detailRecommendation} />
								)}
							</div>
						</div>
					</div>
					{screening && reviewTags}
					{reviewActions && (
						<section
							className="review-controls"
							aria-label="작품 검토"
							aria-busy={reviewActions.busy}
						>
							<fieldset
								className="review-actions review-work-actions"
								aria-label="선택 작품 작업"
							>
								{viewerAction}
								<Button
									ref={organizationButton}
									label={screening ? "작가 표기 관리" : "작품 관리"}
									size="sm"
									variant="secondary"
									icon={<Icon icon="wrench" size="sm" />}
									aria-haspopup="dialog"
									isDisabled={reviewActions.busy}
									onClick={(e) =>
										openOrganization({ tab: "artists" }, e.currentTarget)
									}
								/>
								{artistDestination && (
									<Button
										label={
											artistDestination.planned ? "작가 보관 예정" : "작가 보관"
										}
										aria-pressed={artistDestination.planned}
										size="sm"
										variant="secondary"
										isDisabled={artistDestination.disabled}
										onClick={artistDestination.toggle}
									/>
								)}
								{reading && !screening && (
									<Button
										label="시리즈 만들기·편입"
										size="sm"
										variant="secondary"
										aria-haspopup="dialog"
										isDisabled={reviewActions.busy}
										onClick={(e) =>
											openOrganization({ tab: "series" }, e.currentTarget)
										}
									/>
								)}
								{quickKinds.map((kind) => (
									<Button
										key={kind}
										label={quickButtonLabels[kind]}
										variant="secondary"
										size="sm"
										aria-haspopup="dialog"
										isDisabled={reviewActions.busy}
										onClick={(event) =>
											openQuickKind(kind, event.currentTarget)
										}
									/>
								))}
								{reading ? (
									<Button
										label="목록에서 숨기기"
										size="sm"
										variant="secondary"
										tooltip="Del"
										aria-keyshortcuts="Delete"
										isDisabled={reviewActions.busy}
										onClick={() => reviewActions.hide(detail.fileId)}
									/>
								) : (
									canManageStoredArchive(detail) && (
										<Button
											label="휴지통으로 이동"
											size="sm"
											variant="secondary"
											tooltip="Del"
											aria-keyshortcuts="Delete"
											isDisabled={reviewActions.busy}
											onClick={() =>
												reviewActions.requestDeletion(detail, "trash")
											}
										/>
									)
								)}
								{(reading
									? canDeleteNewArchive(detail)
									: canManageStoredArchive(detail)) && (
									<Button
										label="파일 영구삭제"
										size="sm"
										variant="destructive"
										tooltip="Shift+Del"
										aria-keyshortcuts="Shift+Delete"
										isDisabled={reviewActions.busy}
										onClick={() => reviewActions.requestDeletion(detail)}
									/>
								)}
							</fieldset>
						</section>
					)}
					{organization}
					<ReviewFileInfo path={detail.path} sources={detail.sources} />
				</>
			) : (
				<p>
					{selected
						? "상세 정보를 불러오고 있습니다."
						: reading
							? "검토할 작품을 선택하세요."
							: "작품을 선택하세요."}
				</p>
			)}
		</Card>
	);
}
