import { Badge } from "@astryxdesign/core/Badge";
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
import { useCallback, useEffect, useRef, useState } from "react";
import type { HeldRevisionReport, QuickResult } from "../../lib/quick-curation";
import QuickCurationDialog, {
	type QuickSelection,
} from "../QuickCurationDialog";

const fmt = (n: number) => n.toLocaleString("ko-KR");
const perPage = 30;
export default function HeldRevisionQueue({
	report,
	loading,
	refresh,
	onApplied,
}: {
	report: HeldRevisionReport;
	loading: boolean;
	refresh: () => void;
	onApplied: (result: QuickResult) => void;
}) {
	const [group, setGroup] = useState("");
	const [filter, setFilter] = useState("대기");
	const [page, setPage] = useState(0);
	const [selected, setSelected] = useState<QuickSelection | null>(null);
	const [returning, setReturning] = useState(false);
	const opener = useRef<HTMLButtonElement | null>(null);
	const heading = useRef<HTMLHeadingElement | null>(null);
	const scrollTop = useRef(0);
	const groups = new Map<string, { total: number; available: number }>();
	let both = 0;
	let high = 0;
	let one = 0;
	for (const row of report.rows) {
		const counts = groups.get(row.group) ?? { total: 0, available: 0 };
		counts.total++;
		if (row.available === 2) {
			counts.available++;
			both++;
		}
		if (row.available === 1) one++;
		if (row.priority === "높음" && row.status === "비교 대기") high++;
		groups.set(row.group, counts);
	}
	const sortedGroups = Array.from(groups).sort(
		(a, b) => b[1].total - a[1].total,
	);
	const filtered = report.rows.filter(
		(row) =>
			(!group || row.group === group) &&
			(filter === "전체" ||
				(filter === "대기" && row.status === "비교 대기") ||
				(filter === "높음" &&
					row.priority === "높음" &&
					row.status === "비교 대기") ||
				(filter === "파일" && row.available < 2) ||
				(filter === "보류" && row.status === "사용자 보류")),
	);
	const current = Math.min(
		page,
		Math.max(0, Math.ceil(filtered.length / perPage) - 1),
	);
	const offset = current * perPage;
	const focusList = useCallback(() => {
		requestAnimationFrame(() => {
			const el = opener.current?.isConnected ? opener.current : heading.current;
			const container = el?.closest<HTMLElement>(".workspace-content");
			if (container) container.scrollTop = scrollTop.current;
			el?.focus({ preventScroll: true });
		});
	}, []);
	function back(reclassified: boolean) {
		setSelected(null);
		if (reclassified) refresh();
		focusList();
	}
	useEffect(() => {
		if (returning && !loading) {
			setSelected(null);
			setReturning(false);
			focusList();
		}
	}, [returning, loading, focusList]);
	return (
		<>
			<div hidden={selected !== null} className="held-revision-list">
				<header>
					<h3 tabIndex={-1} ref={heading}>
						자동 정리 보류 <small>{fmt(report.rows.length)}쌍</small>
					</h3>
					<p>
						양쪽 파일 확인 {fmt(both)}쌍 · 개정판 가능성 높음 {fmt(high)}쌍
					</p>
				</header>
				<details className="held-reasons">
					<summary>보류 사유별 집계</summary>
					<p>
						내용이나 순서를 확정할 수 없었던 쌍 중, 짧은 판본의 절반 이상이면서
						최소 3쪽이 같은 순서로 대응하면 먼저 표시합니다. 순위에는 ZIP 안의
						페이지별 크기·체크섬과 이전 검사에서 확인한 쪽을 사용합니다.
					</p>
					<Table aria-label="보류 사유별 집계" density="compact">
						<TableHeader>
							<TableRow>
								<TableHeaderCell>보류 사유</TableHeaderCell>
								<TableHeaderCell>전체 쌍</TableHeaderCell>
								<TableHeaderCell>양쪽 파일 확인</TableHeaderCell>
							</TableRow>
						</TableHeader>
						<TableBody>
							{sortedGroups.map(([name, v]) => (
								<TableRow key={name}>
									<TableCell>{name}</TableCell>
									<TableCell>{fmt(v.total)}</TableCell>
									<TableCell>{fmt(v.available)}</TableCell>
								</TableRow>
							))}
						</TableBody>
					</Table>
					<p>
						파일 한쪽 확인 {fmt(one)}쌍 · 양쪽 모두 확인 필요{" "}
						{fmt(report.rows.length - both - one)}쌍
					</p>
				</details>
				<fieldset className="quick-actions" aria-label="보류 보고서 필터">
					<Selector
						label="보류 사유"
						size="sm"
						value={group || "all"}
						options={[
							{ value: "all", label: "모든 사유" },
							...sortedGroups.map(([name, v]) => ({
								value: name,
								label: `${name} (${fmt(v.total)})`,
							})),
						]}
						onChange={(value) => {
							setGroup(value === "all" ? "" : value);
							setPage(0);
						}}
					/>
					<Selector
						label="표시할 후보"
						size="sm"
						value={filter}
						options={[
							["대기", "비교 대기"],
							["높음", "개정판 가능성 높음"],
							["파일", "파일 확인 필요"],
							["보류", "사용자 보류"],
							["전체", "보고서 전체"],
						].map(([value, label]) => ({ value, label }))}
						onChange={(value) => {
							setFilter(value);
							setPage(0);
						}}
					/>
					<Button
						label="파일 상태 갱신"
						size="sm"
						variant="secondary"
						onClick={refresh}
					/>
				</fieldset>
				{filtered.length === 0 ? (
					<p>이 조건에 해당하는 후보가 없습니다.</p>
				) : (
					<Table
						aria-label="보류된 개정판 후보"
						className="held-candidates"
						density="compact"
						hasHover
					>
						<TableHeader>
							<TableRow>
								<TableHeaderCell scope="col">비교할 작품</TableHeaderCell>
								<TableHeaderCell scope="col">
									보류 사유 · 비교 근거
								</TableHeaderCell>
								<TableHeaderCell scope="col">작업</TableHeaderCell>
							</TableRow>
						</TableHeader>
						<TableBody>
							{filtered.slice(offset, offset + perPage).map((row) => (
								<TableRow key={row.index} data-held-index={row.index}>
									<TableCell>
										{row.titles.map((title, i) => (
											<div key={i === 0 ? "a" : "b"}>
												{title}
												{row.pages[i] !== null && (
													<small> · {row.pages[i]}쪽</small>
												)}
											</div>
										))}
									</TableCell>
									<TableCell>
										{row.status === "비교 대기" && (
											<Badge
												label={
													row.priority === "높음" ? "가능성 높음" : row.priority
												}
												variant={
													row.priority === "높음" ? "success" : "neutral"
												}
											/>
										)}
										<div title={row.reason}>{row.group}</div>
										{row.orderedMatches > 0 && (
											<small>
												순서 대응 {row.orderedMatches}쪽
												{row.pages.every((n) => n !== null)
													? ` · 짧은 판본의 ${row.coverage}%`
													: ""}
											</small>
										)}
									</TableCell>
									<TableCell>
										{row.candidate ? (
											<Button
												size="sm"
												variant="secondary"
												label={
													row.status === "처리 완료"
														? "결과 보기"
														: "두 판본 비교"
												}
												onClick={(event) => {
													if (!row.candidate) return;
													opener.current = event.currentTarget;
													const container =
														event.currentTarget.closest<HTMLElement>(
															".workspace-content",
														);
													scrollTop.current = container?.scrollTop ?? 0;
													if (container) container.scrollTop = 0;
													setSelected({
														candidates: [row.candidate],
														held: { run: report.run, index: row.index },
													});
												}}
											/>
										) : (
											<small>
												{row.available < 2
													? `${row.available}/2 파일 확인`
													: row.status}
											</small>
										)}
									</TableCell>
								</TableRow>
							))}
						</TableBody>
					</Table>
				)}
				{filtered.length > 0 && (
					<nav className="pagination" aria-label="보류 후보 페이지">
						<Button
							label="이전"
							size="sm"
							variant="secondary"
							isDisabled={current === 0}
							onClick={() => setPage(current - 1)}
						/>
						<span>
							{fmt(offset + 1)}–
							{fmt(Math.min(filtered.length, offset + perPage))} /{" "}
							{fmt(filtered.length)}쌍
						</span>
						<Button
							label="다음"
							size="sm"
							variant="secondary"
							isDisabled={offset + perPage >= filtered.length}
							onClick={() => setPage(current + 1)}
						/>
					</nav>
				)}
			</div>
			{selected && (
				<QuickCurationDialog
					selection={selected}
					presentation="page"
					returningToList={returning}
					onDismiss={back}
					onApplied={(result) => {
						if (result.state === "done" || result.state === "held")
							setReturning(true);
						refresh();
						onApplied(result);
					}}
				/>
			)}
		</>
	);
}
