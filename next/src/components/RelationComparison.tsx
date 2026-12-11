import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	TableRow,
} from "@astryxdesign/core/Table";
import type { Relation } from "../lib/curation";

const pageMetrics = [
	{ key: "unchanged", label: "동일" },
	{ key: "added", label: "추가" },
	{ key: "removed", label: "제외" },
	{ key: "modified", label: "교체 후보" },
] as const;

export default function RelationComparison({
	relation,
	selectedFileId,
	disabled,
	comparing,
	onOpen,
	onCompare,
}: {
	relation: Relation;
	selectedFileId?: string;
	disabled: boolean;
	comparing: boolean;
	onOpen: (fileId: string) => void;
	onCompare?: () => void;
}) {
	const { left, right, comparison, stale } = relation;
	const sides = [
		{ label: "기준 작품", edition: left },
		{ label: "비교 작품", edition: right },
	];
	const verifiedPages = stale ? null : comparison;
	const pageCounts = [
		verifiedPages?.leftPages ?? left.pages,
		verifiedPages?.rightPages ?? right.pages,
	];
	const fields = [
		{
			id: "title",
			label: "제목",
			values: sides.map(({ edition }) => edition.title),
		},
		{
			id: "artists",
			label: "작가",
			values: sides.map(({ edition }) => edition.artists.join(", ")),
		},
		{
			id: "language",
			label: "언어",
			values: sides.map(({ edition }) => edition.language),
		},
		{
			id: "pages",
			label: verifiedPages ? "쪽수" : "등록 쪽수",
			values: pageCounts.map((count) =>
				count === null ? null : `${count.toLocaleString()}쪽`,
			),
		},
		{
			id: "sources",
			label: "출처",
			values: sides.map(({ edition }) => edition.sources.join(" · ")),
		},
	].filter(({ id, values }) => id === "pages" || values.some(Boolean));
	return (
		<div className="relation-comparison-content">
			<Table
				className="relation-pair"
				aria-label="작품 정보 비교"
				density="compact"
				dividers="grid"
				verticalAlign="top"
			>
				<colgroup>
					<col className="relation-field" />
					<col />
					<col />
				</colgroup>
				<TableHeader>
					<TableRow>
						<TableHeaderCell scope="col">항목</TableHeaderCell>
						{sides.map(({ label, edition }) => {
							const selected = edition.files.some(
								(file) => file.fileId === selectedFileId,
							);
							return (
								<TableHeaderCell
									scope="col"
									key={edition.editionId}
									data-selected={selected}
								>
									<div className="relation-column-heading">
										{label}
										{selected && <Badge label="선택 작품" />}
									</div>
								</TableHeaderCell>
							);
						})}
					</TableRow>
				</TableHeader>
				<TableBody>
					{fields.map(({ id, label, values }) => {
						const [baseline, target] = values;
						const changed = Boolean(baseline && target && baseline !== target);
						return (
							<TableRow
								key={id}
								data-comparison-field={id}
								data-changed={changed}
							>
								<TableHeaderCell scope="row">
									{label}
									{changed && (
										<small className="relation-field-change">다름</small>
									)}
								</TableHeaderCell>
								<TableCell>
									{baseline || <span className="relation-unknown">미확인</span>}
								</TableCell>
								<TableCell>
									{target || <span className="relation-unknown">미확인</span>}
								</TableCell>
							</TableRow>
						);
					})}
					<TableRow>
						<TableHeaderCell scope="row">파일</TableHeaderCell>
						{sides.map(({ label, edition }) => {
							const files = edition.files.filter(
								(file) => file.state === "available",
							);
							return (
								<TableCell key={edition.editionId}>
									{files.length > 0 ? (
										<div className="relation-file-actions">
											{files.map((file, index) => {
												const name =
													files.length === 1 ? "반디뷰" : `반디뷰 ${index + 1}`;
												return (
													<Button
														key={file.fileId}
														label={`${label} ${name}로 확인`}
														size="sm"
														variant="secondary"
														isDisabled={disabled}
														onClick={() => onOpen(file.fileId)}
													>
														{name}
													</Button>
												);
											})}
										</div>
									) : (
										<span className="relation-unknown">열 수 없음</span>
									)}
								</TableCell>
							);
						})}
					</TableRow>
				</TableBody>
			</Table>
			<section
				className="relation-page-comparison"
				aria-label="페이지 차이"
				aria-busy={comparing}
			>
				<header className="relation-section-heading">
					<h4>페이지 차이</h4>
					<Button
						label="페이지 비교"
						size="sm"
						variant="secondary"
						isDisabled={!onCompare || (disabled && !comparing)}
						isLoading={comparing}
						onClick={onCompare}
					/>
				</header>
				{comparison ? (
					<div className="page-evidence">
						<div className="relation-comparison-status">
							<strong>
								{comparison.sameContent
									? "페이지 내용과 순서가 같음"
									: comparison.orderChanged
										? "페이지 순서 변경"
										: "페이지 차이 있음"}
							</strong>
							{stale && <Badge label="이전 비교 결과" variant="warning" />}
						</div>
						<dl className="relation-page-counts">
							{pageMetrics.map(({ key, label }) => (
								<div
									key={key}
									data-page-difference={key}
									data-changed={key !== "unchanged" && comparison[key] > 0}
								>
									<dt>{label}</dt>
									<dd>{comparison[key].toLocaleString()}</dd>
								</div>
							))}
						</dl>
						<small className="relation-unknown">
							이미지 파일 내용 기준입니다. 재인코딩도 변경으로 표시될 수
							있습니다.
						</small>
					</div>
				) : (
					<p className="relation-unknown">
						{onCompare
							? "페이지 비교를 실행하면 파일 내용과 순서를 대조합니다."
							: "페이지를 비교하려면 양쪽 작품에 열 수 있는 파일이 필요합니다."}
					</p>
				)}
			</section>
		</div>
	);
}
