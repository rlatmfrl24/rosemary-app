import { useEffect, useRef, useState } from "react";
import { type CatalogItem, errorText } from "../lib/library";
import {
	type ArchiveDeletionReceipt,
	deleteNewArchive,
	type NewArchiveDeletion,
	prepareNewArchiveDeletion,
} from "../lib/review";
import ArchiveDeleteDialog from "./ArchiveDeleteDialog";

export default function ScreeningDeleteDialog({
	item,
	focusAction,
	onCancel,
	onDeleted,
}: {
	item: CatalogItem;
	focusAction: boolean;
	onCancel: () => void;
	onDeleted: (receipt: ArchiveDeletionReceipt) => void;
}) {
	const [prepared, setPrepared] = useState<NewArchiveDeletion | null>(null);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const applying = useRef(false);
	useEffect(() => {
		let active = true;
		void prepareNewArchiveDeletion(item.fileId).then(
			(proof) => {
				if (active) setPrepared(proof);
			},
			(reason) => {
				if (active) setError(errorText(reason));
			},
		);
		return () => {
			active = false;
		};
	}, [item.fileId]);

	async function confirm() {
		if (!prepared || applying.current) return;
		applying.current = true;
		setBusy(true);
		try {
			const receipt = await deleteNewArchive(prepared);
			onDeleted(receipt);
		} catch (reason) {
			setError(errorText(reason));
			setPrepared(null);
		} finally {
			applying.current = false;
			setBusy(false);
		}
	}

	return (
		<ArchiveDeleteDialog
			focusAction={focusAction}
			deletion={prepared ?? { title: item.title }}
			busy={busy}
			error={error}
			onCancel={() => {
				if (!applying.current) onCancel();
			}}
			onConfirm={() => void confirm()}
		/>
	);
}
