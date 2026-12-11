const THUMBNAIL_WORKERS = 4;

// Keep IPC requests bounded, even though every card is scheduled immediately.
export class ThumbnailQueue {
	#waiting = new Set<() => Promise<void>>();
	#running = 0;

	schedule(task: () => Promise<void>) {
		this.#waiting.add(task);
		this.#drain();
		return () => {
			this.#waiting.delete(task);
		};
	}

	#drain() {
		for (const task of this.#waiting) {
			if (this.#running >= THUMBNAIL_WORKERS) return;
			this.#waiting.delete(task);
			this.#running++;
			const settled = () => {
				this.#running--;
				this.#drain();
			};
			void task().then(settled, settled);
		}
	}
}
