import { Button } from "@astryxdesign/core/Button";
import { Icon } from "@astryxdesign/core/Icon";
import { Pagination } from "@astryxdesign/core/Pagination";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useEffect, useRef } from "react";
import type { useSeries } from "../app/useSeries";
import {
	type GroupFilter,
	type SeriesShelfFilter,
	seriesFilterLabels,
} from "../lib/curation";
import { SHELF_PAGE_SIZE } from "../lib/shelf";
import { SeriesVolumes } from "./CreatorShelves";
import ShelfBrowser from "./ShelfBrowser";

const searchInputAttributes = { maxLength: 500 };

export default function SeriesBrowser({
	onGroup,
	onBack,
	model,
}: {
	onGroup: (g: GroupFilter, fileId?: string) => void;
	onBack: () => void;
	model: ReturnType<typeof useSeries>;
}) {
	const {
		text,
		setText,
		query,
		setQuery,
		filter,
		setFilter,
		volumes,
		setVolumes,
		setOffset,
		page,
		error,
		revision,
		seriesId,
		setSeriesId,
	} = model;
	const searchForm = useRef<HTMLFormElement>(null);
	const volumeButton = useRef<HTMLButtonElement>(null);
	const returnToVolumes = useRef(volumes !== null);
	useEffect(() => {
		if (!returnToVolumes.current)
			searchForm.current
				?.querySelector("input")
				?.focus({ preventScroll: true });
	}, []);
	const items = page?.items ?? [];
	const selected = items.find((item) => item.id === seriesId) ?? items[0];
	let status: string | undefined;
	if (!page && !error) status = "시리즈를 불러오는 중…";
	if (page?.total === 0)
		status =
			query || filter !== "all"
				? "검색 결과가 없습니다."
				: "등록된 시리즈가 없습니다.";

	return (
		<>
			<div className="series-index-controls">
				<Button
					label="작가·서클 목록으로"
					size="sm"
					variant="ghost"
					onClick={onBack}
				/>
				<label>
					시리즈 명의
					<select
						aria-label="시리즈 명의"
						value={filter}
						onChange={(e) => {
							setFilter(e.target.value as SeriesShelfFilter);
							setOffset(0);
						}}
					>
						{Object.entries(seriesFilterLabels).map(([value, label]) => (
							<option key={value} value={value}>
								{label}
							</option>
						))}
					</select>
				</label>
			</div>
			<ShelfBrowser
				kind="series"
				title={
					page
						? `전체 시리즈 · ${page.total.toLocaleString("ko-KR")}개`
						: "전체 시리즈"
				}
				search={
					<form
						className="shelf-search"
						ref={searchForm}
						onSubmit={(event) => {
							event.preventDefault();
							setQuery(text.trim());
							setOffset(0);
						}}
					>
						<TextInput
							{...searchInputAttributes}
							type="search"
							isLabelHidden
							label="시리즈 검색"
							placeholder="시리즈명·대표 명의 검색"
							startIcon={<Icon icon="search" />}
							value={text}
							onChange={setText}
						/>
						<Button label="찾기" type="submit" variant="secondary" size="sm" />
					</form>
				}
				items={items}
				selected={selected}
				revision={revision}
				error={error}
				status={status}
				onSelect={setSeriesId}
				onGroup={onGroup}
				actions={
					selected && (
						<Button
							label="권별 보기"
							ref={volumeButton}
							variant="primary"
							size="sm"
							isDisabled={selected.workCount === 0}
							onClick={() => {
								setSeriesId(selected.id);
								setVolumes({ id: selected.id, offset: 0 });
							}}
						/>
					)
				}
				footer={
					page &&
					page.total > SHELF_PAGE_SIZE && (
						<Pagination
							className="shelf-pagination"
							label="시리즈 페이지"
							page={page.offset / SHELF_PAGE_SIZE + 1}
							pageSize={SHELF_PAGE_SIZE}
							totalItems={page.total}
							variant="count"
							size="sm"
							onChange={(next) => setOffset((next - 1) * SHELF_PAGE_SIZE)}
						/>
					)
				}
			/>
			{selected && volumes?.id === selected.id && (
				<SeriesVolumes
					series={{
						id: selected.id,
						name: selected.label ?? selected.name,
						registeredName: selected.name,
						workCount: selected.workCount,
					}}
					revision={revision}
					offset={volumes.offset}
					onOffset={(offset) => setVolumes({ id: selected.id, offset })}
					onLibrary={onGroup}
					onClose={() => {
						setVolumes(null);
						requestAnimationFrame(() => volumeButton.current?.focus());
					}}
				/>
			)}
		</>
	);
}
