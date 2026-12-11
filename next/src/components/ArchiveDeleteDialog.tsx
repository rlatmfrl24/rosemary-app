import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog } from "@astryxdesign/core/Dialog";
import { Heading } from "@astryxdesign/core/Heading";
import { useListFocus } from "@astryxdesign/core/hooks";
import { Stack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { useEffect, useId, useRef } from "react";
import { displayPath } from "../lib/library";
import type { StoredArchiveAction } from "../lib/stored-trash";

export default function ArchiveDeleteDialog({
	deletion,
	action = "purge",
	focusAction = false,
	busy,
	error,
	onCancel,
	onConfirm,
}: {
	deletion: { title: string; path?: string } | null;
	action?: StoredArchiveAction;
	focusAction?: boolean;
	busy: boolean;
	error: string;
	onCancel: () => void;
	onConfirm: () => void;
}) {
	const { listRef, handleKeyDown } = useListFocus<HTMLDialogElement>({
		itemSelector: "button:enabled",
		orientation: "both",
		hasHomeEnd: false,
	});
	const sendingToTrash = action === "trash";
	const titleId = useId();
	const descriptionId = useId();
	const checking = Boolean(deletion && !deletion.path && !error);
	const canConfirm = Boolean(deletion?.path) && !busy;
	const heading = useRef<HTMLHeadingElement>(null);
	const confirm = useRef<HTMLButtonElement>(null);
	useEffect(() => {
		if (focusAction && canConfirm && document.activeElement === heading.current)
			confirm.current?.focus({ preventScroll: true });
	}, [canConfirm, focusAction]);
	const cancelButton = (
		<Button
			key="cancel"
			label="취소"
			variant="ghost"
			data-autofocus={!focusAction || undefined}
			isDisabled={busy}
			onClick={onCancel}
		/>
	);
	const confirmButton = (
		<fieldset
			key="confirm"
			className="archive-confirm-action"
			disabled={!canConfirm}
		>
			<Button
				ref={confirm}
				label={sendingToTrash ? "휴지통으로 이동" : "영구삭제"}
				variant="destructive"
				data-autofocus={(focusAction && canConfirm) || undefined}
				isDisabled={!canConfirm}
				isLoading={busy}
				onClick={() => {
					if (canConfirm) onConfirm();
				}}
			/>
		</fieldset>
	);
	return (
		<Dialog
			ref={listRef}
			className="archive-delete-dialog"
			isOpen={Boolean(deletion)}
			width="min(480px, calc(100vw - 32px))"
			purpose="form"
			padding={4}
			role="alertdialog"
			aria-labelledby={titleId}
			aria-describedby={descriptionId}
			style={focusAction ? { animationName: "none" } : undefined}
			onOpenChange={(open) => {
				if (!open && !busy) onCancel();
			}}
			onKeyDownCapture={(event) => {
				const activation = event.key === "Enter" || event.key === " ";
				if (
					event.key === "Escape" ||
					(activation &&
						(event.repeat ||
							event.nativeEvent.isComposing ||
							(event.target instanceof HTMLButtonElement &&
								event.target.getAttribute("aria-disabled") === "true")))
				) {
					event.preventDefault();
					return;
				}
				if (!busy && !event.repeat && !event.nativeEvent.isComposing)
					handleKeyDown(event);
			}}
			onKeyUpCapture={(event) => {
				if (event.key !== "Escape") return;
				// Wait for release so a held Escape stays scoped to this modal.
				event.preventDefault();
				if (!busy && !event.nativeEvent.isComposing) onCancel();
			}}
		>
			<Stack direction="vertical" gap={3}>
				<Heading
					level={2}
					id={titleId}
					ref={heading}
					tabIndex={-1}
					data-autofocus={(focusAction && !canConfirm) || undefined}
				>
					{sendingToTrash ? "장서 휴지통으로 이동" : "파일 영구삭제"}
				</Heading>
				<Text type="body" color="secondary" id={descriptionId}>
					{deletion &&
						`‘${deletion.title}’ ${
							sendingToTrash
								? "파일을 휴지통으로 옮깁니다. 30일 동안 복원할 수 있으며, 만료 후 앱이 실행 중일 때 자동으로 영구삭제합니다."
								: "파일을 영구삭제합니다. 휴지통에서 복구할 수 없습니다."
						}${deletion.path ? `\n${displayPath(deletion.path)}` : ""}`}
				</Text>
				{checking && <Text role="status">삭제할 파일 확인 중…</Text>}
				{error && <Banner role="alert" status="error" title={error} />}
				<Stack direction="horizontal" gap={2} hAlign="end" wrap="wrap">
					{focusAction
						? [confirmButton, cancelButton]
						: [cancelButton, confirmButton]}
				</Stack>
			</Stack>
		</Dialog>
	);
}
