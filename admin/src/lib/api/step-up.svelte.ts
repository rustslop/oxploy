// The confirmation a session gives before it destroys something (IAM-035), as the admin holds it
// between the API client and the dialog that asks for it (`StepUpPrompt.svelte`).

/** The header a confirmed request carries (`oxploy_domain::step_up::STEP_UP_HEADER`). */
export const STEP_UP_HEADER = "x-oxploy-step-up";

/** What `POST /auth/step-up` answers: the grant itself, and how many seconds it lasts. */
export type StepUpGrant = { grant: string; expires_in: number };

type Waiting = { resolve: (grant: string) => void; reject: (error: Error) => void };

// The requests the API held for a confirmation, waiting for the dialog; and the last grant, sent
// with the next requests until it runs out so that one confirmation covers a whole series.
let waiting = $state<Waiting[]>([]);
let grant: { value: string; until: number } | null = null;

/** Whether a request waits for the dialog. */
export function stepUpPending(): boolean {
	return waiting.length > 0;
}

/** The grant to send while the last one lasts, or `null`. */
export function liveStepUpGrant(): string | null {
	return grant && grant.until > Date.now() ? grant.value : null;
}

/** Forget the last grant, as the API refused it. */
export function forgetStepUpGrant(): void {
	grant = null;
}

/** Hold a refused request until the dialog answers. It rejects when the dialog is dismissed. */
export function askStepUp(): Promise<string> {
	return new Promise((resolve, reject) => {
		waiting = [...waiting, { resolve, reject }];
	});
}

/** The dialog proved the user again: the held request goes on with the grant. */
export function answerStepUp(answer: StepUpGrant): void {
	grant = { value: answer.grant, until: Date.now() + answer.expires_in * 1000 };
	const held = waiting;
	waiting = [];
	for (const request of held) request.resolve(answer.grant);
}

/** The dialog was dismissed: the held request fails as cancelled. */
export function dismissStepUp(): void {
	const held = waiting;
	waiting = [];
	for (const request of held) request.reject(new Error("Cancelled: the action still needs a confirmation."));
}
