import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useEffect, useState } from "react";
import type { useIntake } from "../app/useIntake";
import type { useRetention } from "../app/useRetention";
import type { CatalogStatus } from "../lib/catalog";
import { chooseIntakePath } from "../lib/intake";
import {
	chooseViewer,
	displayPath,
	errorText,
	loadViewerSettings,
	type ViewerSettings,
} from "../lib/library";
import StorageSettingsForm from "./StorageSettingsForm";

export default function PathsSettings({
	intake,
	retention,
	catalog,
}: {
	intake: ReturnType<typeof useIntake>;
	retention: ReturnType<typeof useRetention>;
	catalog: CatalogStatus | null;
}) {
	const [viewer, setViewer] = useState<ViewerSettings | null>(null);
	const [viewerBusy, setViewerBusy] = useState(true);
	const [viewerError, setViewerError] = useState("");
	useEffect(() => {
		let current = true;
		void loadViewerSettings()
			.then((settings) => {
				if (current) setViewer(settings);
			})
			.catch((error) => {
				if (current) setViewerError(errorText(error));
			})
			.finally(() => {
				if (current) setViewerBusy(false);
			});
		return () => {
			current = false;
		};
	}, []);

	async function selectViewer() {
		setViewerBusy(true);
		setViewerError("");
		try {
			const settings = await chooseViewer();
			if (settings) setViewer(settings);
		} catch (error) {
			setViewerError(errorText(error));
		} finally {
			setViewerBusy(false);
		}
	}

	const { status, draft, setDraft, busy, action, error } = intake;
	const disabled = busy || status === null;
	return (
		<>
			<section className="settings-group">
				<h2>다운로드</h2>
				<TextInput
					label="다운로드 폴더"
					value={draft.downloadRoot}
					isDisabled={disabled}
					onChange={(downloadRoot) =>
						setDraft((current) => ({ ...current, downloadRoot }))
					}
				/>
				<TextInput
					label="외부 다운로더 설치 폴더"
					value={draft.downloaderDir}
					isDisabled={disabled}
					onChange={(downloaderDir) =>
						setDraft((current) => ({ ...current, downloaderDir }))
					}
				/>
				<p className="help-text">
					Hitomi Downloader와 같은 다운로드 폴더를 사용하세요.
				</p>
				<div className="review-actions">
					<Button
						label="다운로드 폴더 선택"
						variant="secondary"
						size="sm"
						isDisabled={disabled}
						onClick={() =>
							void action(async () => {
								const path = await chooseIntakePath();
								if (path)
									setDraft((current) => ({
										...current,
										downloadRoot: displayPath(path),
									}));
							})
						}
					/>
					<Button
						label="다운로드 경로 저장"
						variant="primary"
						size="sm"
						isDisabled={disabled}
						onClick={() => void intake.saveSettings("paths")}
					/>
				</div>
				{error && <Banner role="alert" status="error" title={error} />}
			</section>
			<StorageSettingsForm model={retention} />
			<section className="settings-group">
				<h2>반디뷰</h2>
				<code>
					{viewer
						? displayPath(viewer.path)
						: viewerBusy
							? "실행 파일 확인 중"
							: "경로 확인 필요"}
				</code>
				<div className="review-actions">
					<Button
						label="실행 파일 선택"
						size="sm"
						variant="secondary"
						isDisabled={viewerBusy}
						onClick={() => void selectViewer()}
					/>
				</div>
				{viewerError && (
					<Banner role="alert" status="error" title={viewerError} />
				)}
			</section>
			<section className="settings-group storage-info">
				<h2>카탈로그</h2>
				<code>{catalog ? displayPath(catalog.path) : "경로 확인 중"}</code>
				<p className="help-text">
					형식 {catalog?.catalog.schemaVersion ?? "…"} · 작품{" "}
					{catalog?.catalog.works.toLocaleString() ?? "…"} · 판본{" "}
					{catalog?.catalog.editions.toLocaleString() ?? "…"}
				</p>
			</section>
		</>
	);
}
