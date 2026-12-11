import { useCallback, useEffect, useRef, useState } from "react";
import { LatestRequest } from "../lib/latest-request";
import { errorText } from "../lib/library";

export function useReviewRead<T>(load: () => Promise<T | null>) {
	const requests = useRef(new LatestRequest());
	const [value, setValue] = useState<T | null>(null);
	const [error, setError] = useState("");
	const reload = useCallback(() => {
		setValue(null);
		setError("");
		void requests.current.run(load, setValue, (reason) =>
			setError(errorText(reason)),
		);
	}, [load]);
	useEffect(() => {
		reload();
		const current = requests.current;
		return () => current.invalidate();
	}, [reload]);
	return { value, setValue, error, setError, reload };
}
