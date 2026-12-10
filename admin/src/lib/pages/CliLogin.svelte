<script lang="ts">
	import { push, router } from "svelte-spa-router";
	import OnboardingLayout from "$lib/layouts/OnboardingLayout.svelte";
	import { branding } from "$lib/stores/branding.svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import { Button } from "$lib/components/ui/button";
	import { ApiError, cliLoginApi, TOKEN_SCOPES, type CliRequest, type TokenScope } from "$lib/api/client";

	// The page `oxploy login` sends the person to (IAM-036): it shows what the CLI asked for, which
	// is read with the user code of the link, and lets the signed-in user approve or deny it.
	const userCode = $derived(new URLSearchParams(router.querystring).get("user_code")?.trim() ?? "");
	// Where to come back to after signing in: someone not signed in cannot read the request.
	const afterSignIn = $derived(`/cli-login?user_code=${encodeURIComponent(userCode)}`);

	let request: CliRequest | null = $state(null);
	let loading = $state(true);
	let error = $state("");
	let answered = $state<"approved" | "denied" | null>(null);
	let answerError = $state("");
	let pending = $state(false);

	async function read() {
		loading = true;
		error = "";
		request = null;
		try {
			request = await cliLoginApi.request(userCode);
		} catch (e) {
			if (e instanceof ApiError && e.status === 401) {
				push(`/?next=${encodeURIComponent(afterSignIn)}`);
			} else {
				error = e instanceof Error ? e.message : String(e);
			}
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		if (userCode) read();
	});

	async function answer(action: "approve" | "deny") {
		answerError = "";
		pending = true;
		try {
			await (action === "approve" ? cliLoginApi.approve(userCode) : cliLoginApi.deny(userCode));
			answered = action === "approve" ? "approved" : "denied";
		} catch (e) {
			answerError = e instanceof Error ? e.message : String(e);
		} finally {
			pending = false;
		}
	}

	function scopeLabel(scope: TokenScope): string {
		return TOKEN_SCOPES.find((entry) => entry.value === scope)?.label ?? scope;
	}

	/** The API writes its times as UTC without a zone; a ninth fractional digit is more than a date holds. */
	function when(iso: string): string {
		const date = new Date(iso.trim().replace(" ", "T").replace(/(\.\d{3})\d+/, "$1") + "Z");
		return Number.isNaN(date.getTime()) ? iso : date.toLocaleString();
	}
</script>

<svelte:head>
	<title>CLI sign-in — {branding.name}</title>
</svelte:head>

<OnboardingLayout>
	<div class="flex flex-col gap-2 text-center">
		<h1 class="flex flex-row items-center justify-center gap-2 text-2xl font-semibold tracking-tight">
			<Logo class="size-12" />
			Sign in from the command line
		</h1>
		{#if request}
			<p class="text-sm text-muted-foreground">
				<code class="font-mono">{request.user_code}</code> asks to sign in as you.
			</p>
		{/if}
	</div>

	{#if !userCode}
		<p class="text-center text-sm text-muted-foreground">
			This link has no code. Run <code class="font-mono">oxploy login</code> again and follow the link it prints.
		</p>
	{:else if loading}
		<p role="status" class="text-center text-sm text-muted-foreground">Reading the request…</p>
	{:else if error}
		<div role="alert" class="flex flex-col items-center gap-3 text-center text-sm text-destructive">
			<span>{error}</span>
			<Button variant="outline" onclick={read}>Try again</Button>
		</div>
	{:else if answered}
		<div role="status" class="flex flex-col items-center gap-2 text-center text-sm">
			{#if answered === "approved"}
				<p>Approved. Go back to your terminal: <code class="font-mono">oxploy</code> signs in within a few seconds, with a key that may do what was asked.</p>
			{:else}
				<p>Denied. <code class="font-mono">oxploy</code> is told so, and stops.</p>
			{/if}
			<Button variant="outline" onclick={() => push("/dashboard/settings/api-keys")}>Go to the dashboard</Button>
		</div>
	{:else if request}
		<dl class="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[auto_1fr]">
			<dt class="text-muted-foreground">From</dt>
			<dd class="font-medium">{request.device_name}</dd>
			<dt class="text-muted-foreground">Address</dt>
			<dd class="font-mono text-xs">{request.client_ip ?? "—"}</dd>
			<dt class="text-muted-foreground">The key may</dt>
			<dd>{request.scopes.map(scopeLabel).join(", ")}</dd>
			<dt class="text-muted-foreground">The key lasts</dt>
			<dd>{request.expires_in_days === null ? "until it is revoked" : `${request.expires_in_days} day${request.expires_in_days === 1 ? "" : "s"}`}</dd>
			<dt class="text-muted-foreground">Asked at</dt>
			<dd>{when(request.created_at)}</dd>
			<dt class="text-muted-foreground">Runs out</dt>
			<dd>{when(request.expires_at)}</dd>
		</dl>
		<p class="text-sm text-muted-foreground">
			Approve only what you started: the key signs the CLI in as you, as far as the scopes above allow.
		</p>
		{#if answerError}
			<p role="alert" class="text-sm text-destructive">{answerError}</p>
		{/if}
		<div class="flex gap-4">
			<Button variant="outline" class="flex-1" disabled={pending} onclick={() => answer("deny")}>Deny</Button>
			<Button class="flex-1" disabled={pending} onclick={() => answer("approve")}>
				{pending ? "Working…" : "Approve"}
			</Button>
		</div>
	{/if}
</OnboardingLayout>
