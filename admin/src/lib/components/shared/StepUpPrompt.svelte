<script lang="ts">
	import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "$lib/components/ui/dialog";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { authApi } from "$lib/api/client";
	import { answerStepUp, dismissStepUp, stepUpPending } from "$lib/api/step-up.svelte";

	// The confirmation an instance can ask of a session before it destroys something (IAM-035).
	// The API client holds the refused request until this dialog answers with the grant of
	// `POST /auth/step-up`, or fails it when the dialog is dismissed.
	let password = $state("");
	let code = $state("");
	let error = $state("");
	let pending = $state(false);

	const open = $derived(stepUpPending());

	// Every request held starts with nothing typed.
	$effect(() => {
		void open;
		password = "";
		code = "";
		error = "";
	});

	async function confirm(event: SubmitEvent) {
		event.preventDefault();
		error = "";
		pending = true;
		try {
			answerStepUp(await authApi.stepUp(password ? { password } : { code: code.trim() }));
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			pending = false;
		}
	}
</script>

<Dialog open={open} onOpenChange={(value) => { if (!value) dismissStepUp(); }}>
	<DialogContent class="sm:max-w-md" showCloseButton={false}>
		<DialogHeader>
			<DialogTitle>Confirm it is you</DialogTitle>
			<DialogDescription>
				This instance asks you to confirm again before something is destroyed. The confirmation lasts five minutes.
			</DialogDescription>
		</DialogHeader>
		<form onsubmit={confirm} class="flex flex-col gap-4">
			<div class="flex flex-col gap-2">
				<Label for="step-up-password">Password</Label>
				<Input id="step-up-password" type="password" autocomplete="current-password" bind:value={password} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="step-up-code">Or a 2FA code</Label>
				<Input id="step-up-code" inputmode="numeric" maxlength={8} autocomplete="one-time-code" class="font-mono" bind:value={code} />
			</div>
			{#if error}
				<p role="alert" class="text-sm text-destructive">{error}</p>
			{/if}
			<DialogFooter>
				<Button type="button" variant="outline" disabled={pending} onclick={dismissStepUp}>Cancel</Button>
				<Button type="submit" disabled={pending || (!password && !code.trim())}>
					{pending ? "Confirming…" : "Confirm"}
				</Button>
			</DialogFooter>
		</form>
	</DialogContent>
</Dialog>
