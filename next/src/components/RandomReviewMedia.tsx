import { useEffect, useState } from "react";
import { errorText } from "../lib/library";
import { randomReviewSamples } from "../lib/personal";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookThumbnail from "./BookThumbnail";

const covers = new ThumbnailQueue();

export default function RandomReviewMedia({
	fileId,
	format,
}: {
	fileId: string;
	format: string;
}) {
	const supported = ["zip", "cbz"].includes(format.toLowerCase());
	const [samples, setSamples] = useState<
		{ page: number; src: string }[] | null
	>(null);
	const [selected, setSelected] = useState<number | null>(null);
	const [error, setError] = useState("");
	useEffect(() => {
		if (!supported) return;
		let current = true;
		let images: { page: number; src: string }[] = [];
		void randomReviewSamples(fileId)
			.then((pages) => {
				if (!current) return;
				images = pages.map(({ page, image }) => ({
					page,
					src: URL.createObjectURL(image),
				}));
				setSamples(images);
				setSelected(images[Math.floor(images.length / 2)]?.page ?? null);
			})
			.catch((error) => {
				if (current) setError(errorText(error));
			});
		return () => {
			current = false;
			for (const { src } of images) URL.revokeObjectURL(src);
		};
	}, [fileId, supported]);
	const scene = samples?.find(({ page }) => page === selected);

	return (
		<div className="random-media">
			<div className="random-media-stage">
				<figure className="random-cover">
					<figcaption>표지</figcaption>
					<BookThumbnail fileId={supported ? fileId : null} queue={covers} />
				</figure>
				<figure className="random-scene">
					<figcaption>대표 장면{scene ? ` · ${scene.page}쪽` : ""}</figcaption>
					{scene ? (
						<img
							src={scene.src}
							alt={`대표 장면 ${scene.page}쪽`}
							decoding="async"
						/>
					) : (
						<p role={error ? "alert" : "status"}>
							{!supported
								? "ZIP·CBZ에서 페이지를 미리볼 수 있습니다."
								: error ||
									(samples
										? "미리볼 본문 페이지가 없습니다."
										: "페이지 불러오는 중…")}
						</p>
					)}
				</figure>
			</div>
			{samples && samples.length > 0 && (
				<section aria-labelledby="random-samples-title">
					<h3 id="random-samples-title">일부 미리보기</h3>
					<div className="random-samples">
						{samples.map(({ page, src }) => (
							<button
								type="button"
								className="random-sample"
								key={page}
								aria-label={`${page}쪽 미리보기`}
								aria-pressed={page === selected}
								onClick={() => setSelected(page)}
							>
								<img src={src} alt="" decoding="async" />
								<span>{page}쪽</span>
							</button>
						))}
					</div>
				</section>
			)}
		</div>
	);
}
