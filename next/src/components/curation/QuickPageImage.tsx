import { Button } from "@astryxdesign/core/Button";
import { type ReactNode, type Ref, useEffect, useState } from "react";
import { errorText } from "../../lib/library";
import { type ComparedPage, quickPage } from "../../lib/quick-curation";

export type PagePreviewState = "loading" | "ready" | "failed";

export function pageResolution(page: ComparedPage) {
	return page.width && page.height
		? `${page.width.toLocaleString()} × ${page.height.toLocaleString()}px`
		: null;
}

export default function QuickPageImage({
	fileId,
	page,
	label,
	imageRef,
	onPageStatus,
	onZoom,
	children,
}: {
	fileId: string;
	page: ComparedPage | null;
	label?: string;
	imageRef?: Ref<HTMLImageElement>;
	onPageStatus?: (
		fileId: string,
		page: number,
		state: PagePreviewState,
	) => void;
	onZoom?: (url: string, opener: HTMLButtonElement) => void;
	children?: ReactNode;
}) {
	const [attempt, setAttempt] = useState(0);
	const [image, setImage] = useState<{
		key: string;
		url: string | null;
		error?: string;
	}>();
	const number = page?.number;
	const key = `${fileId}:${number}:${attempt}`;
	useEffect(() => {
		if (number === undefined) return;
		onPageStatus?.(fileId, number, "loading");
		let active = true;
		let url: string | null = null;
		void quickPage(fileId, number).then(
			(value) => {
				if (active) {
					url = value;
					setImage({ key, url });
					if (!url) onPageStatus?.(fileId, number, "failed");
				} else if (value) URL.revokeObjectURL(value);
			},
			(error) => {
				if (active) {
					setImage({ key, url: null, error: errorText(error) });
					onPageStatus?.(fileId, number, "failed");
				}
			},
		);
		return () => {
			active = false;
			if (url) URL.revokeObjectURL(url);
		};
	}, [fileId, key, number, onPageStatus]);
	const current = image?.key === key ? image : undefined;
	const pageImage = current?.url ? (
		<img
			key={key}
			ref={imageRef}
			src={current.url}
			alt={label ?? `${number}쪽 미리보기`}
			onLoad={() => {
				if (number !== undefined) onPageStatus?.(fileId, number, "ready");
			}}
			onError={() => {
				setImage({
					key,
					url: null,
					error: "미리보기 이미지를 읽을 수 없습니다.",
				});
				if (number !== undefined) onPageStatus?.(fileId, number, "failed");
			}}
		/>
	) : null;
	return (
		<figure className="quick-page" aria-busy={Boolean(page && !current)}>
			<div className="quick-page-image">
				{current?.url ? (
					onZoom ? (
						<button
							type="button"
							className="page-zoom-trigger"
							aria-label={`${label ?? `${String(number)}쪽`} 확대`}
							title="페이지 확대"
							onClick={(event) => {
								if (current.url) onZoom(current.url, event.currentTarget);
							}}
						>
							{pageImage}
						</button>
					) : (
						pageImage
					)
				) : (
					<div className="quick-page-status" role="status">
						<span>
							{!page
								? "대응 쪽 없음"
								: current
									? (current.error ?? "미리볼 수 없는 이미지입니다.")
									: "페이지를 불러오는 중…"}
						</span>
						{(current?.error || (onPageStatus && current?.url === null)) && (
							<Button
								label="미리보기 다시 시도"
								size="sm"
								variant="secondary"
								onClick={() => setAttempt((value) => value + 1)}
							/>
						)}
					</div>
				)}
			</div>
			{page && (
				<figcaption>
					{page.number}쪽 · {pageResolution(page) ?? "해상도 미확인"}
				</figcaption>
			)}
			{children}
		</figure>
	);
}
