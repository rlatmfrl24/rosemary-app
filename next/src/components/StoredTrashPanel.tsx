import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	TableRow,
} from "@astryxdesign/core/Table";
import { useEffect, useRef, useState } from "react";
import { useStoredArchiveDialog } from "../app/useStoredArchiveDialog";
import { displayPath, errorText } from "../lib/library";
import type { ArchiveDeletionReceipt } from "../lib/review";
import {
	loadStoredTrash,
	restoreStoredArchive,
	type StoredTrashItem,
} from "../lib/stored-trash";
import ArchiveDeleteDialog from "./ArchiveDeleteDialog";

const date = new Intl.DateTimeFormat("ko-KR", {
	dateStyle: "medium",
	timeStyle: "short",
});
const phaseLabels = {
	moving: "이동 대기",
	held: "보관 중",
	restoring: "복원 대기",
	purging: "삭제 대기",
};

export default function StoredTrashPanel({
	revision,
	onChanged,
}: {
	revision: number;
	onChanged: (receipt: ArchiveDeletionReceipt) => void;
}) {
	const [page, setPage] = useState<Awaited<
		ReturnType<typeof loadStoredTrash>
	> | null>(null);
	const [offset, setOffset] = useState(0);
	const [selectedId, setSelectedId] = useState("");
	const [loading, setLoading] = useState(true);
	const [restoring, setRestoring] = useState(false);
	const [refresh, setRefresh] = useState(0);
	const [error, setError] = useState("");
	const [loadError, setLoadError] = useState("");
	const [notice, setNotice] = useState("");
	const restoreLock = useRef(false);
	const disposal = useStoredArchiveDialog((receipt) => {
		setNotice("파일을 영구삭제했습니다.");
		onChanged(receipt);
	});
	const locked =
		loading || restoring || disposal.busy || Boolean(disposal.confirmation);
	const selected = page?.items.find((item) => item.operationId === selectedId);
	useEffect(() => {
		const query = { revision, refresh, offset };
		let active = true;
		setLoading(true);
		setLoadError("");
		void loadStoredTrash(query.offset).then(
			(received) => {
				if (!active) return;
				setPage(received);
				setSelectedId((current) =>
					received.items.some((item) => item.operationId === current)
						? current
						: (received.items[0]?.operationId ?? ""),
				);
				setLoading(false);
			},
			(e) => {
				if (!active) return;
				setLoadError(errorText(e));
				setLoading(false);
			},
		);
		return () => {
			active = false;
		};
	}, [revision, refresh, offset]);

	async function restore(item: StoredTrashItem) {
		if (locked || restoreLock.current) return;
		restoreLock.current = true;
		setRestoring(true);
		setError("");
		setNotice("");
		try {
			const receipt = await restoreStoredArchive(item);
			setNotice("원래 경로에 복원했습니다.");
			onChanged(receipt);
		} catch (e) {
			setError(errorText(e));
			setRefresh((n) => n + 1);
		} finally {
			restoreLock.current = false;
			setRestoring(false);
		}
	}

	return (
		<section
			className="stored-trash"
			aria-label="장서 휴지통"
			aria-busy={locked}
		>
			<div className="review-list-toolbar">
				<h2>{page ? `${page.total.toLocaleString()}개 작품` : "휴지통"}</h2>
				<fieldset className="reading-controls" aria-label="휴지통 작업">
					<Button
						label="복원"
						size="sm"
						variant="primary"
						isDisabled={locked || !selected}
						onClick={() => {
							if (selected) void restore(selected);
						}}
					/>
					<Button
						label="영구삭제"
						size="sm"
						variant="destructive"
						isDisabled={
							locked ||
							!selected ||
							(!["held", "purging"].includes(selected.phase) &&
								!(selected.phase === "restoring" && selected.held))
						}
						onClick={() => {
							if (selected) disposal.request(selected.fileId, "purge");
						}}
					/>
					<Button
						label="다시 불러오기"
						size="sm"
						variant="secondary"
						isDisabled={locked}
						onClick={() => {
							setError("");
							setRefresh((n) => n + 1);
						}}
					/>
				</fieldset>
			</div>
			{(loadError || error || (!disposal.confirmation && disposal.error)) && (
				<Banner
					role="alert"
					status="error"
					title={loadError || error || disposal.error}
				/>
			)}
			{(loading || restoring || notice) && (
				<p role="status">
					{restoring ? "복원 중…" : loading ? "휴지통 불러오는 중…" : notice}
				</p>
			)}
			{page?.items.length ? (
				<Table
					className="retention-table stored-trash-table"
					density="compact"
					hasHover
					aria-label="휴지통 목록"
				>
					<TableHeader>
						<TableRow>
							<TableHeaderCell>작품</TableHeaderCell>
							<TableHeaderCell>원래 경로</TableHeaderCell>
							<TableHeaderCell>이동일</TableHeaderCell>
							<TableHeaderCell>자동 삭제 예정</TableHeaderCell>
							<TableHeaderCell>상태</TableHeaderCell>
						</TableRow>
					</TableHeader>
					<TableBody>
						{page.items.map((item) => (
							<TableRow key={item.operationId}>
								<TableCell>
									<button
										type="button"
										className="trash-title"
										data-file-id={item.fileId}
										aria-pressed={item.operationId === selectedId}
										onClick={() => {
											setSelectedId(item.operationId);
											setError("");
											setNotice("");
										}}
									>
										{item.title}
									</button>
								</TableCell>
								<TableCell>
									<span className="detail-path">
										{displayPath(item.originalPath)}
									</span>
								</TableCell>
								<TableCell>
									{item.movedAt === null
										? "—"
										: date.format(item.movedAt * 1_000)}
								</TableCell>
								<TableCell>
									{item.held
										? "보류"
										: item.expiresAt === null
											? "—"
											: date.format(item.expiresAt * 1_000)}
								</TableCell>
								<TableCell>
									<span>
										{item.held ? "확인 필요" : phaseLabels[item.phase]}
									</span>
									{item.problem && (
										<small className="trash-problem">{item.problem}</small>
									)}
								</TableCell>
							</TableRow>
						))}
					</TableBody>
				</Table>
			) : !loading && !loadError ? (
				<p>휴지통이 비어 있습니다.</p>
			) : null}
			{page && page.total > 50 && (
				<fieldset className="reading-controls" aria-label="휴지통 페이지">
					<Button
						label="이전"
						size="sm"
						isDisabled={locked || page.offset === 0}
						onClick={() => setOffset(page.offset - 50)}
					/>
					<span>
						{(page.offset + 1).toLocaleString()}–
						{(page.offset + page.items.length).toLocaleString()}
					</span>
					<Button
						label="다음"
						size="sm"
						isDisabled={locked || page.offset + 50 >= page.total}
						onClick={() => setOffset(page.offset + 50)}
					/>
				</fieldset>
			)}
			<ArchiveDeleteDialog
				deletion={disposal.confirmation}
				busy={disposal.busy}
				error={disposal.error}
				onCancel={disposal.cancel}
				onConfirm={disposal.confirm}
			/>
		</section>
	);
}
