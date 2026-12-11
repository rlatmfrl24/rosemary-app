import { array, bool, num, record, str } from "./library.ts";

export const SHELF_PAGE_SIZE = 50;

export interface ShelfWorks {
	workCount: number;
	previews: { fileId: string; title: string; canPreview: boolean }[];
}

export function decodeShelfWorks(shelf: Record<string, unknown>): ShelfWorks {
	const workCount = num(shelf.workCount);
	const previews = array(shelf.previews).map((value) => {
		const preview = record(value);
		const fileId = str(preview.fileId);
		if (!fileId || fileId.length > 128)
			throw new Error("작품 미리보기를 확인해주세요.");
		return {
			fileId,
			title: str(preview.title),
			canPreview: bool(preview.canPreview),
		};
	});
	if (
		previews.length !== Math.min(8, workCount) ||
		new Set(previews.map(({ fileId }) => fileId)).size !== previews.length
	)
		throw new Error("작품 미리보기를 확인해주세요.");
	return { workCount, previews };
}
