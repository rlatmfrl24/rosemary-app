import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Selector } from "@astryxdesign/core/Selector";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	TableRow,
} from "@astryxdesign/core/Table";
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { GroupFilter } from "../../lib/curation";
import { errorText } from "../../lib/library";
import {
	candidateTitle,
	type QuickCandidate,
	type QuickKind,
	type QuickResult,
	type QuickState,
	quickButtonLabels,
	quickLabels,
	quickQueue,
} from "../../lib/quick-curation";
import QuickCurationDialog from "../QuickCurationDialog";

const stages = [
	{ value: "pending", label: "확인 대기" },
	{ value: "held", label: "보류" },
	{ value: "done", label: "처리 완료" },
];
export interface CurationTabProps {
	revision: number;
	onChanged: () => void;
	onApplied: (result: QuickResult) => void;
	onGroup: (group: GroupFilter) => void;
}

export default function CurationCandidateQueue({
	kind,
	revision,
	onApplied,
	refreshLabel = "후보 갱신",
	toolbar,
	feedback,
	children,
}: Pick<CurationTabProps, "revision" | "onApplied"> & {
	kind: QuickKind;
	refreshLabel?: string;
	toolbar?: ReactNode;
	feedback?: ReactNode;
	children: ReactNode;
}) {
	const [filter, setFilter] = useState<QuickState>("pending");
	const [offset, setOffset] = useState(0);
	const [attempt, setAttempt] = useState(0);
	const requestKey = [kind, filter, offset, attempt, revision].join(":");
	const [result, setResult] = useState<{
		key: string;
		page: Awaited<ReturnType<typeof quickQueue>> | null;
		error: string;
	}>();
	useEffect(() => {
		let active = true;
		void quickQueue(kind, filter, offset).then(
			(page) => {
				if (!active) return;
				if (offset >= page.total && offset > 0) {
					setOffset(Math.max(0, Math.floor((page.total - 1) / 50) * 50));
				} else setResult({ key: requestKey, page, error: "" });
			},
			(error) => {
				if (active)
					setResult({ key: requestKey, page: null, error: errorText(error) });
			},
		);
		return () => {
			active = false;
		};
	}, [kind, filter, offset, requestKey]);
	const current = result?.key === requestKey ? result : null;
	const page = current?.page;
	const [selected, setSelected] = useState<QuickCandidate | null>(null);
	const [returning, setReturning] = useState(false);
	const opener = useRef<HTMLButtonElement>(null);
	const refresh = useRef<HTMLButtonElement>(null);
	const scroll = useRef<{ container: HTMLElement; top: number }>(null);
	const restoreFocus = useRef(false);
	useEffect(() => {
		if (returning && current) {
			restoreFocus.current = true;
			setSelected(null);
			setReturning(false);
		}
	}, [returning, current]);
	const inline = kind === "revision";
	useEffect(() => {
		if (selected || !current || !restoreFocus.current) return;
		restoreFocus.current = false;
		const saved = scroll.current;
		scroll.current = null;
		const target = opener.current?.isConnected
			? opener.current
			: refresh.current;
		if (saved) saved.container.scrollTop = saved.top;
		target?.focus({ preventScroll: true });
	}, [current, selected]);
	const actionLabel = filter === "done" ? "결과 보기" : quickButtonLabels[kind];
	function changeFilter(next: QuickState) {
		setFilter(next);
		setOffset(0);
	}
	return (
		<>
			<div
				className="quick-curation-content"
				aria-busy={!current}
				hidden={inline && selected !== null}
			>
				<fieldset className="quick-actions" aria-label="후보 목록 도구">
					<Selector
						label="처리 상태"
						size="sm"
						value={filter}
						options={stages}
						onChange={(value) => changeFilter(value as QuickState)}
					/>
					<Button
						ref={refresh}
						label={refreshLabel}
						size="sm"
						variant="secondary"
						onClick={() => {
							changeFilter("pending");
							setAttempt((n) => n + 1);
						}}
					/>
					{toolbar}
					{page && <small>{page.total.toLocaleString()}개</small>}
				</fieldset>
				{feedback}
				{current?.error && (
					<Banner title={current.error} role="alert" status="error" />
				)}
				{!current && <p role="status">후보를 불러오는 중입니다.</p>}
				{page?.items.length === 0 && <p>표시할 작품이 없습니다.</p>}
				{Boolean(page?.items.length) && (
					<Table
						aria-label={`${quickLabels[kind]} 후보 목록`}
						className="quick-candidate-table"
						density="compact"
						hasHover
					>
						<colgroup>
							<col />
							<col />
							<col className="quick-candidate-action-col" />
						</colgroup>
						<TableHeader>
							<TableRow>
								<TableHeaderCell scope="col">작품</TableHeaderCell>
								<TableHeaderCell scope="col">확인할 내용</TableHeaderCell>
								<TableHeaderCell scope="col">작업</TableHeaderCell>
							</TableRow>
						</TableHeader>
						<TableBody>
							{page?.items.map((candidate) => (
								<TableRow key={candidate.id}>
									<TableCell>{candidateTitle(candidate)}</TableCell>
									<TableCell>{candidate.reason}</TableCell>
									<TableCell>
										<Button
											label={actionLabel}
											aria-label={`${candidateTitle(candidate)} · ${actionLabel}`}
											size="sm"
											variant="secondary"
											aria-haspopup={inline ? undefined : "dialog"}
											onClick={(event) => {
												opener.current = event.currentTarget;
												if (inline) {
													const container =
														event.currentTarget.closest<HTMLElement>(
															".workspace-content",
														);
													if (container) {
														scroll.current = {
															container,
															top: container.scrollTop,
														};
														container.scrollTop = 0;
													}
												}
												setSelected(candidate);
											}}
										/>
									</TableCell>
								</TableRow>
							))}
						</TableBody>
					</Table>
				)}
				{page && page.total > 50 && (
					<nav className="pagination" aria-label="후보 목록 페이지">
						<Button
							label="이전"
							variant="secondary"
							size="sm"
							isDisabled={offset === 0}
							onClick={() => setOffset(offset - 50)}
						/>
						<span>
							{offset + 1}–{Math.min(offset + 50, page.total)} / {page.total}
						</span>
						<Button
							label="다음"
							variant="secondary"
							size="sm"
							isDisabled={offset + 50 >= page.total}
							onClick={() => setOffset(offset + 50)}
						/>
					</nav>
				)}
				{children}
			</div>
			{selected && (
				<QuickCurationDialog
					key={selected.id}
					selection={{ candidates: [selected] }}
					presentation={inline ? "page" : "dialog"}
					returningToList={returning}
					onApplied={(saved) => {
						if (
							selected.kind === "revision" &&
							(saved.state === "done" || saved.state === "held")
						)
							setReturning(true);
						setAttempt((n) => n + 1);
						onApplied(saved);
					}}
					onDismiss={(reclassified) => {
						if (reclassified) setAttempt((n) => n + 1);
						restoreFocus.current = true;
						setSelected(null);
					}}
				/>
			)}
		</>
	);
}
