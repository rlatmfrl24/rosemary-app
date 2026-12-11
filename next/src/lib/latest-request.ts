export class LatestRequest {
	#version = 0;
	invalidate() {
		this.#version++;
	}
	async run<T>(
		load: (isCurrent: () => boolean) => Promise<T>,
		accept: (value: T) => void,
		reject: (error: unknown) => void,
	) {
		const version = ++this.#version;
		let pending = true;
		const isCurrent = () => pending && version === this.#version;
		try {
			const value = await load(isCurrent);
			if (isCurrent()) accept(value);
		} catch (error) {
			if (isCurrent()) reject(error);
		} finally {
			pending = false;
		}
	}
}
