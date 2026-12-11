import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { IconButton } from "@astryxdesign/core/IconButton";
import {
	SegmentedControl,
	SegmentedControlItem,
} from "@astryxdesign/core/SegmentedControl";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import type { useIntake } from "../app/useIntake";
import {
	chooseIntakePath,
	connectIntake,
	dismissIntake,
	type IntakeItem,
	initialIntakeList,
} from "../lib/intake";
import { displayPath, errorText } from "../lib/library";
import IntakeTable from "./IntakeTable";

const Dialog = lazy(() =>
	import("@astryxdesign/core/Dialog").then(({ Dialog }) => ({
		default: Dialog,
	})),
);
const DialogHeader = lazy(() =>
	import("@astryxdesign/core/Dialog").then(({ DialogHeader }) => ({
		default: DialogHeader,
	})),
);
const AlertDialog = lazy(() =>
	import("@astryxdesign/core/AlertDialog").then(({ AlertDialog }) => ({
		default: AlertDialog,
	})),
);
const TextInput = lazy(() =>
	import("@astryxdesign/core/TextInput").then(({ TextInput }) => ({
		default: TextInput,
	})),
);
const IncomingRelations = lazy(() => import("./IncomingRelations"));
const startLabel = "수집 시작";

export default function IntakePanel({
	model,
	onSettings,
	onPaths,
}: {
	model: ReturnType<typeof useIntake>;
	onSettings: () => void;
	onPaths: () => void;
}) {
	const {
		status,
		busy,
		phase,
		downloaderLaunchComplete,
		error,
		stopping,
		canStop,
		requestStop,
		fileKey,
		setFileKey,
		filePath,
		setFilePath,
		publish,
		action,
		cycle,
		confirmDownloader,
		setConfirmDownloader,
		launchDownloader,
		dispatchAll,
		dispatchItem,
		reconcile,
		progressError,
		selectPage,
		readCurrentPage,
	} = model;
	const cycleLabel = canStop
		? "중단"
		: status?.resumePhase
			? "이어서"
			: startLabel;
	const list = status?.list ?? initialIntakeList;
	const recent = list === "recentDownloads" || list === "recentExcluded";
	const excluded = list === "recentExcluded" || list === "historyExcluded";
	const downloadsList = recent ? "recentDownloads" : "historyDownloads";
	const excludedList = recent ? "recentExcluded" : "historyExcluded";
	const queueTotal = status?.counts[list] ?? 0;
	const panel = useRef<HTMLElement>(null);
	const [relation, setRelation] = useState<IntakeItem | null>(null);
	const [dismissal, setDismissal] = useState<IntakeItem | null>(null);
	const [dismissError, setDismissError] = useState("");
	const [connectError, setConnectError] = useState("");
	const [showErrors, setShowErrors] = useState(false);
	const [dialogsOpened, setDialogsOpened] = useState(Boolean(fileKey));
	const [focusIndex, setFocusIndex] = useState<number | null>(null);
	const errors = [
		...new Set([error, progressError, status?.run?.error].filter(Boolean)),
	];
	const fileTitle = status?.items.find(
		(item) => item.sourceKey === fileKey,
	)?.title;
	function closeFile() {
		if (!busy) setFileKey("");
	}
	useEffect(() => {
		if (busy || focusIndex === null || dismissal) return;
		const frame = requestAnimationFrame(() => {
			const buttons = panel.current?.querySelectorAll<HTMLButtonElement>(
				'.intake-table tbody button[aria-haspopup="menu"]',
			);
			const next = buttons?.[Math.min(focusIndex, buttons.length - 1)];
			(
				next ??
				panel.current?.querySelector<HTMLElement>(".intake-table-scroll")
			)?.focus();
			setFocusIndex(null);
		});
		return () => cancelAnimationFrame(frame);
	}, [busy, dismissal, focusIndex]);
	return (
		<section
			className="intake-panel"
			ref={panel}
			data-configured={status?.configured ?? false}
		>
			<fieldset className="intake-toolbar" aria-label="수집 작업">
				<div className="intake-actions">
					<Button
						className="intake-cycle"
						label={cycleLabel}
						size="sm"
						variant={canStop ? "destructive" : "primary"}
						isDisabled={canStop ? stopping : busy || !status?.configured}
						onClick={canStop ? requestStop : () => void cycle(false)}
					>
						<span className="intake-cycle-label" data-start-label={startLabel}>
							{cycleLabel}
						</span>
					</Button>
					<Button
						label={`대기작 ${(status?.pending ?? 0).toLocaleString()}건 전송`}
						size="sm"
						variant="secondary"
						isDisabled={busy || !status?.configured || status.pending === 0}
						onClick={() => void dispatchAll()}
					/>
					<Button
						label="완료 파일 대조"
						size="sm"
						variant="secondary"
						isDisabled={busy}
						onClick={() => void reconcile()}
					/>
					<Button
						label="다운로더 실행"
						size="sm"
						variant="secondary"
						isDisabled={busy || status === null}
						onClick={() => void launchDownloader()}
					/>
					{status && !status.settings.downloadRoot && (
						<Button
							label="경로 설정"
							size="sm"
							variant="ghost"
							onClick={onPaths}
						/>
					)}
				</div>
				<IconButton
					label="수집 설정"
					tooltip="수집 설정"
					size="sm"
					variant="ghost"
					onClick={onSettings}
					icon={
						<span className="intake-gear" aria-hidden="true">
							⚙︎
						</span>
					}
				/>
			</fieldset>
			<section
				className="intake-overview"
				aria-label="수집 목록 구분 및 현황"
				// biome-ignore lint/a11y/noNoninteractiveTabindex: This row needs keyboard scrolling in narrow windows.
				tabIndex={0}
			>
				<div className="intake-filters">
					<SegmentedControl
						label="수집 회차"
						size="sm"
						value={recent ? "recent" : "history"}
						onChange={(scope) =>
							void selectPage(
								scope === "recent"
									? excluded
										? "recentExcluded"
										: "recentDownloads"
									: excluded
										? "historyExcluded"
										: "historyDownloads",
							)
						}
					>
						<SegmentedControlItem value="recent" label="신규 수집" />
						<SegmentedControlItem value="history" label="기존 기록" />
					</SegmentedControl>
					<SegmentedControl
						label="수집 항목 분류"
						size="sm"
						value={list}
						onChange={(value) =>
							void selectPage(
								value === excludedList ? excludedList : downloadsList,
							)
						}
					>
						<SegmentedControlItem
							value={downloadsList}
							label={`다운로드 ${status?.counts[downloadsList] ?? 0}건`}
						/>
						<SegmentedControlItem
							value={excludedList}
							label={`제외 ${status?.counts[excludedList] ?? 0}건`}
						/>
					</SegmentedControl>
				</div>
				<div className="intake-summary" role="status">
					{status ? (
						<span>
							수집 {status.total}건 · 전송 대기 {status.pending}건 · 외부 확인
							중 {status.waiting}건 · 검토 등록 {status.ready}건
						</span>
					) : (
						<span>수집 내역 불러오는 중…</span>
					)}
					{busy ? (
						<span>{stopping ? "중단 요청 중" : phase || "처리 중"}</span>
					) : downloaderLaunchComplete ? (
						<span>다운로더 실행 요청 완료</span>
					) : (
						status?.run && (
							<span>
								{status.run.state === "complete"
									? "기준 작품 도달"
									: status.run.state === "blocked"
										? "확인 후 이어서"
										: status.run.state === "stopped"
											? "수집 종료"
											: "이어받기 대기"}
								{" · "}
								{status.run.pages}페이지
							</span>
						)
					)}
				</div>
			</section>
			{errors.length > 0 && (
				<Banner
					className="intake-feedback"
					role="alert"
					status="error"
					title={errors[0]}
					endContent={
						<Button
							label="오류 보기"
							size="sm"
							variant="ghost"
							onClick={() => {
								setDialogsOpened(true);
								setShowErrors(true);
							}}
						/>
					}
				/>
			)}
			<IntakeTable
				items={status?.items ?? []}
				offset={status?.offset ?? 0}
				busy={busy}
				emptyMessage={
					status === null
						? "불러오는 중…"
						: status.configured
							? excluded
								? "제외된 작품이 없습니다."
								: "다운로드 항목이 없습니다."
							: status.settings.downloadRoot
								? "수집 조건을 설정해주세요."
								: "경로 설정에서 다운로드 폴더를 지정해주세요."
				}
				onDispatch={(key) => void dispatchItem(key)}
				onConnect={(key) => {
					setDialogsOpened(true);
					setFileKey(key);
					setFilePath("");
					setConnectError("");
				}}
				onRelations={(item) => {
					setDialogsOpened(true);
					setRelation(item);
				}}
				onDismiss={(item) => {
					setDialogsOpened(true);
					setDismissError("");
					setDismissal(item);
				}}
			/>
			{status && (
				<div className="intake-pagination">
					<span>
						{status.items.length
							? `${status.offset + 1}–${status.offset + status.items.length}`
							: "0"}
						{" / "}
						{queueTotal.toLocaleString()}건
					</span>
					<fieldset aria-label="수집 목록 페이지">
						<Button
							label="이전 신작"
							size="sm"
							variant="secondary"
							isDisabled={status.offset === 0}
							onClick={() =>
								void selectPage(list, Math.max(0, status.offset - 50))
							}
						/>
						<Button
							label="다음 신작"
							size="sm"
							variant="secondary"
							isDisabled={status.offset + 50 >= queueTotal}
							onClick={() => void selectPage(list, status.offset + 50)}
						/>
					</fieldset>
				</div>
			)}
			{(dialogsOpened || confirmDownloader) && (
				<Suspense
					fallback={
						<span role="status" className="sr-only">
							대화상자를 불러오고 있습니다…
						</span>
					}
				>
					<Dialog
						isOpen={Boolean(fileKey)}
						onOpenChange={(open) => {
							if (!open) closeFile();
						}}
						purpose="form"
						width={560}
						className="intake-dialog"
					>
						<DialogHeader title="완료 파일 연결" subtitle={fileTitle} />
						{fileKey && (
							<div className="intake-connect">
								<p className="help-text">
									다운로드 폴더 안의 ZIP/CBZ만 연결할 수 있습니다.
								</p>
								<TextInput
									label="압축 파일 절대 경로"
									value={filePath}
									onChange={setFilePath}
									isDisabled={busy}
								/>
								{connectError && (
									<Banner role="alert" status="error" title={connectError} />
								)}
								<div className="review-actions">
									<Button
										label="압축 파일 선택"
										variant="secondary"
										size="sm"
										isDisabled={busy}
										onClick={() =>
											void action(async () => {
												setConnectError("");
												try {
													const p = await chooseIntakePath(true);
													if (p) setFilePath(displayPath(p));
												} catch (err) {
													setConnectError(errorText(err));
												}
											})
										}
									/>
									<Button
										label="확인·등록"
										variant="primary"
										size="sm"
										isDisabled={busy || !filePath}
										onClick={() =>
											void action(async () => {
												setConnectError("");
												try {
													const index =
														status?.items.findIndex(
															(item) => item.sourceKey === fileKey,
														) ?? 0;
													publish(
														await readCurrentPage(
															await connectIntake(fileKey, filePath),
														),
													);
													setFileKey("");
													setFocusIndex(Math.max(0, index));
												} catch (err) {
													setConnectError(errorText(err));
												}
											})
										}
									/>
									<Button
										label="취소"
										variant="ghost"
										size="sm"
										isDisabled={busy}
										onClick={closeFile}
									/>
								</div>
							</div>
						)}
					</Dialog>
					<Dialog
						isOpen={Boolean(relation)}
						onOpenChange={(open) => {
							if (!open) setRelation(null);
						}}
						width={560}
						className="intake-dialog"
					>
						<DialogHeader
							title="관계 확인"
							subtitle={relation?.title}
							onOpenChange={() => setRelation(null)}
						/>
						{relation && (
							<IncomingRelations
								key={relation.sourceKey}
								sourceKey={relation.sourceKey}
							/>
						)}
					</Dialog>
					<Dialog
						isOpen={showErrors && errors.length > 0}
						onOpenChange={setShowErrors}
						width={560}
						className="intake-dialog"
					>
						<DialogHeader title="수집 오류" onOpenChange={setShowErrors} />
						{errors.map((message) => (
							<p key={message}>{message}</p>
						))}
					</Dialog>
					<AlertDialog
						isOpen={confirmDownloader}
						onOpenChange={setConfirmDownloader}
						title="다운로더를 실행할까요?"
						description="Hitomi Downloader가 꺼져 있습니다. 실행 후 API에 연결되면 수집을 이어갑니다."
						cancelLabel="취소"
						actionLabel="다운로더 실행"
						actionVariant="primary"
						onAction={() => {
							setConfirmDownloader(false);
							void cycle(true);
						}}
					/>
					<AlertDialog
						isOpen={Boolean(dismissal)}
						onOpenChange={(open) => {
							if (!open && !busy) setDismissal(null);
						}}
						title="수집 목록에서 삭제"
						description={
							dismissError ||
							`‘${dismissal?.title ?? ""}’을(를) 이후 전송과 자동 파일 등록에서 제외합니다. 기존 장서, 파일, 다운로더 작업은 보존됩니다.`
						}
						cancelLabel="취소"
						actionLabel="목록에서 삭제"
						isActionLoading={busy && Boolean(dismissal)}
						onAction={() => {
							if (!dismissal || !status || busy) return;
							void action(async () => {
								setDismissError("");
								try {
									const next = await dismissIntake(
										dismissal.sourceKey,
										status.offset,
										list,
									);
									const index = status.items.findIndex(
										(item) => item.sourceKey === dismissal.sourceKey,
									);
									publish(next);
									setFocusIndex(
										next.offset < status.offset
											? next.items.length - 1
											: Math.max(0, index),
									);
									setDismissal(null);
								} catch (err) {
									setDismissError(errorText(err));
								}
							});
						}}
					/>
				</Suspense>
			)}
		</section>
	);
}
