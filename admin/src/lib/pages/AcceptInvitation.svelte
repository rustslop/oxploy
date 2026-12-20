<script lang="ts">
	import { onMount } from "svelte";
	import { push, router } from "svelte-spa-router";
	import { tokenFromLink } from "$lib/link-token";
	import OnboardingLayout from "$lib/layouts/OnboardingLayout.svelte";
	import { branding } from "$lib/stores/branding.svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import { Button } from "$lib/components/ui/button/index.js";
	import { CardContent } from "$lib/components/ui/card/index.js";
	import { AlertTriangle, CheckCircle, Mail, User } from "lucide-svelte";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	interface InvitationDetails {
		token: string;
		email: string;
		invited_by: string;
		created_at: string;
		expires_at: string;
		status: string;
	}

	// ── State ────────────────────────────────────────────────────────────

	let error: string | null = $state(null);
	let success = $state(false);
	let isLoading = $state(false);
	let isAccepting = $state(false);
	let isDeclining = $state(false);
	let invitation: InvitationDetails | null = $state(null);

	// ── Helpers ──────────────────────────────────────────────────────────

	function getToken(): string {
		return tokenFromLink(router.querystring ?? "", window.location.search);
	}

	// ── Fetch invitation details ─────────────────────────────────────────

	onMount(() => {
		void fetchInvitation();
	});

	async function fetchInvitation() {
		const token = getToken();
		if (!token) {
			error = "Invalid or missing invitation token.";
			return;
		}

		isLoading = true;
		error = null;
		try {
			invitation = await apiFetch<InvitationDetails>(`/invitations/${token}`);
		} catch (e) {
			error = e instanceof Error ? e.message : "Failed to load invitation details";
		} finally {
			isLoading = false;
		}
	}

	// ── Actions ──────────────────────────────────────────────────────────

	async function handleAccept() {
		const token = getToken();
		if (!token) return;

		isAccepting = true;
		error = null;
		try {
			await apiFetch<{ ok: boolean }>(`/invitations/${token}/accept`, { method: "POST" });
			success = true;
			setTimeout(() => push("/"), 3000);
		} catch (e) {
			error = e instanceof Error ? e.message : "Failed to accept invitation";
		} finally {
			isAccepting = false;
		}
	}

	async function handleDecline() {
		const token = getToken();
		if (!token) return;

		isDeclining = true;
		error = null;
		try {
			await apiFetch<{ ok: boolean }>(`/invitations/${token}/decline`, { method: "POST" });
			success = true;
			setTimeout(() => push("/"), 3000);
		} catch (e) {
			error = e instanceof Error ? e.message : "Failed to decline invitation";
		} finally {
			isDeclining = false;
		}
	}

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", {
				month: "long",
				day: "numeric",
				year: "numeric",
				hour: "2-digit",
				minute: "2-digit",
			});
		} catch {
			return iso;
		}
	}
</script>

<svelte:head>
	<title>Accept Invitation — {branding.name}</title>
</svelte:head>

<OnboardingLayout>
	<!-- Heading -->
	<div class="flex flex-col space-y-2 text-center">
		<h1 class="flex flex-row items-center justify-center gap-2 text-2xl font-semibold tracking-tight">
			<Logo class="size-12" />
			Accept Invitation
		</h1>
		<p class="text-sm text-muted-foreground">
			You have been invited to join an Oxploy organization
		</p>
	</div>

	<!-- Error banner -->
	{#if error}
		<div class="my-2 flex flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950">
			<AlertTriangle class="size-4 text-red-600 dark:text-red-400" />
			<span class="text-sm text-red-600 dark:text-red-400">{error}</span>
		</div>
	{/if}

	<!-- Success banner -->
	{#if success}
		<div class="my-2 flex flex-row items-center gap-2 rounded-lg bg-green-50 p-2 dark:bg-green-950">
			<CheckCircle class="size-4 text-green-600 dark:text-green-400" />
			<span class="text-sm text-green-600 dark:text-green-400">
				Invitation processed successfully. Redirecting to sign in...
			</span>
		</div>
	{/if}

	<CardContent class="p-0">
		{#if isLoading}
			<div class="animate-pulse flex flex-col gap-4 p-4">
				<div class="h-6 bg-muted rounded w-48"></div>
				<div class="h-4 bg-muted rounded w-64"></div>
				<div class="h-4 bg-muted rounded w-56"></div>
				<div class="h-10 bg-muted rounded w-full mt-2"></div>
			</div>
		{:else if invitation}
			<div class="flex flex-col gap-4">
				<!-- Invitation details card -->
				<div class="rounded-xl border p-5 flex flex-col gap-4">
					<h2 class="text-sm font-semibold flex items-center gap-2">
						<Mail class="size-4 text-muted-foreground" />
						Invitation Details
					</h2>

					<div class="flex flex-col gap-3 text-sm">
						<div class="flex items-center justify-between">
							<span class="text-muted-foreground">Email</span>
							<span class="font-medium">{invitation.email}</span>
						</div>
						<div class="flex items-center justify-between">
							<span class="text-muted-foreground">Invited by</span>
							<span class="font-medium flex items-center gap-1.5">
								<User class="size-3.5" />
								{invitation.invited_by}
							</span>
						</div>
						<div class="flex items-center justify-between">
							<span class="text-muted-foreground">Sent</span>
							<span class="text-xs">{formatDate(invitation.created_at)}</span>
						</div>
						<div class="flex items-center justify-between">
							<span class="text-muted-foreground">Expires</span>
							<span class="text-xs">{formatDate(invitation.expires_at)}</span>
						</div>
						<div class="flex items-center justify-between">
							<span class="text-muted-foreground">Status</span>
							<span class="text-xs font-medium px-2 py-0.5 rounded-full bg-blue-500/10 text-blue-600">
								{invitation.status}
							</span>
						</div>
					</div>
				</div>

				<!-- Actions -->
				{#if !success}
					<div class="flex flex-col gap-2">
						<Button
							class="w-full"
							onclick={handleAccept}
							disabled={isAccepting || isDeclining}
						>
							{isAccepting ? "Accepting..." : "Accept Invitation"}
						</Button>
						<Button
							variant="outline"
							class="w-full"
							onclick={handleDecline}
							disabled={isAccepting || isDeclining}
						>
							{isDeclining ? "Declining..." : "Decline"}
						</Button>
					</div>
				{/if}
			</div>
		{:else if !error}
			<div class="flex flex-col items-center gap-3 py-8 text-center text-sm text-muted-foreground">
				<Mail class="size-8 opacity-40" />
				<span>No invitation found.</span>
			</div>
		{/if}

		<!-- Footer links -->
		<div class="flex flex-row justify-center mt-4 gap-2 text-center text-sm">
			<a href="/" class="text-muted-foreground hover:underline">
				Back to sign in
			</a>
		</div>

		<div class="p-2"></div>
	</CardContent>
</OnboardingLayout>
