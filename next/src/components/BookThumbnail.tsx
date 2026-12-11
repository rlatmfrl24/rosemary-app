import { useEffect, useState } from "react";
import { archiveThumbnail } from "../lib/library";
import type { ThumbnailQueue } from "../lib/thumbnail-queue";

export default function BookThumbnail({
	fileId,
	queue,
	onFinished,
}: {
	fileId: string | null;
	queue: ThumbnailQueue;
	onFinished?: (id: string) => void;
}) {
	const [src, setSrc] = useState<string | null>(null);
	const finish = () => {
		if (fileId) onFinished?.(fileId);
	};
	useEffect(() => {
		if (!fileId) return;
		let active = true;
		let url = "";
		const cancel = queue.schedule(async () => {
			try {
				const image = await archiveThumbnail(fileId);
				if (!active) return;
				url = image ? URL.createObjectURL(image) : "";
			} catch {
				if (!active) return;
			}
			setSrc(url);
			if (!url) onFinished?.(fileId);
		});
		return () => {
			active = false;
			cancel();
			if (url) URL.revokeObjectURL(url);
		};
	}, [fileId, queue, onFinished]);

	return (
		<span className="book-thumbnail" aria-hidden="true">
			{src ? (
				<img
					src={src}
					alt=""
					decoding="async"
					onLoad={finish}
					onError={() => {
						setSrc("");
						finish();
					}}
				/>
			) : !fileId || src === "" ? (
				"미리보기 없음"
			) : (
				"미리보기 불러오는 중"
			)}
		</span>
	);
}
