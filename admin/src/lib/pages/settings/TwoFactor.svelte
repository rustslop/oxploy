<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
	} from "$lib/components/ui/dialog/index.js";
	import { usersApi, authApi } from "$lib/api/client";
	import {
		Shield,
		ShieldCheck,
		ShieldAlert,
		Copy,
		Download,
		Check,
		Key,
		AlertTriangle,
		QrCode,
	} from "lucide-svelte";

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	// Enroll flow
	let enrollStep: "idle" | "verify_password" | "scan_qr" = $state("idle");
	let enrollPassword = $state("");
	let enrollSecret = $state("");
	let enrollQrSvg = $state("");
	let verificationCode = $state("");
	let showRecoveryCodes = $state(false);
	let initialRecoveryCodes = $state<string[]>([]);

	// Disable flow
	let showDisableDialog = $state(false);
	let disablePassword = $state("");

	// Regenerate backup codes flow
	let showRegenerateDialog = $state(false);
	let regeneratePassword = $state("");

	// UI helpers
	let copiedSecret = $state(false);
	let copiedCodes = $state(false);

	// ---------------------------------------------------------------------------
	// Queries & Mutations
	// ---------------------------------------------------------------------------

	const user = useQuery(() => usersApi.me());

	const enrollMut = useMutation(
		(body: { password?: string }) => authApi.enroll2FA(body),
		{
			onSuccess: (data) => {
				enrollSecret = data.secret;
				enrollQrSvg = data.qr_svg_b64;
				initialRecoveryCodes = data.recovery_codes;
				enrollStep = "scan_qr";
				enrollPassword = "";
			},
		},
	);

	const verifyMut = useMutation(
		(body: { code: string }) => authApi.verify2FA(body),
		{
			onSuccess: () => {
				user.refetch();
				showRecoveryCodes = true;
				verificationCode = "";
			},
		},
	);

	const disableMut = useMutation(
		(body: { password?: string; code?: string }) => authApi.disable2FA(body),
		{
			onSuccess: () => {
				user.refetch();
				showDisableDialog = false;
				disablePassword = "";
			},
		},
	);

	const regenerateMut = useMutation(
		(body: { password?: string; code?: string }) => authApi.generateBackupCodes(body),
		{
			onSuccess: (data) => {
				initialRecoveryCodes = data.recovery_codes;
				showRegenerateDialog = false;
				showRecoveryCodes = true;
				regeneratePassword = "";
			},
		},
	);

	// ---------------------------------------------------------------------------
	// Handlers
	// ---------------------------------------------------------------------------

	function startEnroll() {
		enrollStep = "verify_password";
		enrollPassword = "";
	}

	function submitEnrollPassword() {
		enrollMut.mutate({ password: enrollPassword || undefined });
	}

	function proof(entry: string) {
		return /^\d{6}$/.test(entry) ? { password: entry, code: entry } : { password: entry };
	}

	function submitVerificationCode() {
		const code = verificationCode.replace(/\s/g, "");
		if (code.length !== 6) return;
		verifyMut.mutate({ code });
	}

	function handleDisable() {
		if (!disablePassword) return;
		disableMut.mutate(proof(disablePassword));
	}

	function handleRegenerate() {
		if (!regeneratePassword) return;
		regenerateMut.mutate(proof(regeneratePassword));
	}

	async function copyToClipboard(text: string) {
		try {
			await navigator.clipboard.writeText(text);
			return true;
		} catch {
			return false;
		}
	}

	async function copySecret() {
		const ok = await copyToClipboard(enrollSecret);
		if (ok) {
			copiedSecret = true;
			setTimeout(() => (copiedSecret = false), 2000);
		}
	}

	async function copyCodes() {
		const ok = await copyToClipboard(initialRecoveryCodes.join("\n"));
		if (ok) {
			copiedCodes = true;
			setTimeout(() => (copiedCodes = false), 2000);
		}
	}

	function downloadCodes() {
		const content = initialRecoveryCodes.join("\n");
		const blob = new Blob([content], { type: "text/plain" });
		const url = URL.createObjectURL(blob);
		const a = document.createElement("a");
		a.href = url;
		a.download = "oxploy-recovery-codes.txt";
		document.body.appendChild(a);
		a.click();
		document.body.removeChild(a);
		URL.revokeObjectURL(url);
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<h1 class="text-2xl font-semibold tracking-tight">Two-Factor Authentication</h1>

			{#if user.isLoading}
				<div class="animate-pulse flex flex-col gap-4">
					{#each Array(3) as _}
						<div class="h-10 bg-muted rounded"></div>
					{/each}
				</div>
			{:else if user.data?.two_factor_enabled}
				<!-- ═══ 2FA Enabled State ═══ -->
				<div class="flex flex-col gap-6 max-w-2xl">
					<Card class="border-emerald-200 dark:border-emerald-900">
						<CardHeader>
							<div class="flex items-center justify-between">
								<div class="flex items-center gap-3">
									<ShieldCheck class="size-5 text-emerald-600" />
									<div>
										<CardTitle class="text-base">Two-Factor Authentication is enabled</CardTitle>
										<CardDescription>
											Your account is protected with an authenticator app.
										</CardDescription>
									</div>
								</div>
								<Badge variant="outline" class="border-emerald-300 text-emerald-700 dark:border-emerald-700 dark:text-emerald-400">
									<Check class="size-3 mr-1" />
									Enabled
								</Badge>
							</div>
						</CardHeader>
					</Card>

					<!-- Recovery Codes Section -->
					{#if showRecoveryCodes}
						<div class="flex flex-col gap-3">
							<h2 class="text-sm font-semibold">Recovery Codes</h2>
							<p class="text-xs text-muted-foreground">
								Store these codes in a safe place. Each code can only be used once.
							</p>
							<div class="grid grid-cols-2 sm:grid-cols-3 gap-2">
								{#each initialRecoveryCodes as code}
									<div class="rounded-md border bg-muted/50 px-3 py-2 font-mono text-sm">
										{code}
									</div>
								{/each}
							</div>
							<div class="flex items-center gap-2">
								<Button variant="outline" size="sm" onclick={copyCodes}>
									{#if copiedCodes}
										<Check class="size-4 mr-1" />
										Copied
									{:else}
										<Copy class="size-4 mr-1" />
										Copy codes
									{/if}
								</Button>
								<Button variant="outline" size="sm" onclick={downloadCodes}>
									<Download class="size-4 mr-1" />
									Download
								</Button>
								<Button variant="ghost" size="sm" onclick={() => (showRecoveryCodes = false)}>
									Hide codes
								</Button>
							</div>
						</div>
					{:else}
						<div class="flex flex-col gap-3">
							<h2 class="text-sm font-semibold">Recovery Codes</h2>
							<p class="text-xs text-muted-foreground">
								Recovery codes can be used to access your account if you lose your authenticator device.
							</p>
							<Button variant="outline" class="w-fit" onclick={() => (showRecoveryCodes = true)}>
								<Key class="size-4 mr-2" />
								View recovery codes
							</Button>
						</div>
					{/if}

					<Separator />

					<!-- Actions -->
					<div class="flex flex-col gap-3">
						<h2 class="text-sm font-semibold">Actions</h2>
						<div class="flex items-center gap-2">
							<Button variant="outline" class="w-fit" onclick={() => { showRegenerateDialog = true; regeneratePassword = ""; }}>
								<Key class="size-4 mr-2" />
								Regenerate Backup Codes
							</Button>
							<Button variant="outline" class="w-fit text-red-600 hover:text-red-700" onclick={() => { showDisableDialog = true; disablePassword = ""; }}>
								<ShieldAlert class="size-4 mr-2" />
								Disable 2FA
							</Button>
						</div>
					</div>
				</div>
			{:else}
				<!-- ═══ 2FA Not Enabled State ═══ -->
				<div class="flex flex-col gap-6 max-w-2xl">
					{#if enrollStep === "idle"}
						<Card>
							<CardHeader>
								<div class="flex items-center gap-3">
									<Shield class="size-5 text-muted-foreground" />
									<div>
										<CardTitle class="text-base">Enable Two-Factor Authentication</CardTitle>
										<CardDescription>
											Add an extra layer of security to your account by requiring a code from your authenticator app in addition to your password.
										</CardDescription>
									</div>
								</div>
							</CardHeader>
						</Card>
						<Button class="w-fit" onclick={startEnroll}>
							<Shield class="size-4 mr-2" />
							Get Started
						</Button>
					{:else if enrollStep === "verify_password"}
						<Card>
							<CardHeader>
								<CardTitle class="text-base">Verify your password</CardTitle>
								<CardDescription>
									Enter your current password to start setting up two-factor authentication. Leave it empty if you sign in only through a provider.
								</CardDescription>
							</CardHeader>
						</Card>
						<div class="flex flex-col gap-3 max-w-sm">
							<div class="flex flex-col gap-2">
								<Label for="enroll-pw">Current password</Label>
								<Input
									id="enroll-pw"
									type="password"
									bind:value={enrollPassword}
									placeholder="Enter your password"
								/>
							</div>
							{#if enrollMut.isError}
								<p class="text-xs text-red-500">{enrollMut.error ?? "Failed to verify password"}</p>
							{/if}
							<div class="flex items-center gap-2">
								<Button onclick={submitEnrollPassword} disabled={enrollMut.isPending}>
									{enrollMut.isPending ? "Verifying..." : "Continue"}
								</Button>
								<Button variant="outline" onclick={() => { enrollStep = "idle"; enrollPassword = ""; enrollMut.reset?.(); }}>
									Cancel
								</Button>
							</div>
						</div>
					{:else if enrollStep === "scan_qr"}
						{#if !verifyMut.isSuccess}
							<Card>
								<CardHeader>
									<CardTitle class="text-base">Scan QR Code</CardTitle>
									<CardDescription>
										Scan this QR code with your authenticator app (Google Authenticator, Authy, etc.), then enter the verification code below.
									</CardDescription>
								</CardHeader>
							</Card>

							<div class="flex flex-col items-center gap-4">
								<!-- QR Code placeholder / actual QR -->
								{#if enrollQrSvg}
									<div class="rounded-lg border p-4 bg-white">
										{@html enrollQrSvg}
									</div>
								{:else}
									<div class="flex items-center justify-center w-48 h-48 rounded-lg border-2 border-dashed border-muted-foreground/30 bg-muted/30">
										<div class="flex flex-col items-center gap-2 text-muted-foreground">
											<QrCode class="size-8" />
											<span class="text-xs text-center">Scan with your<br />authenticator app</span>
										</div>
									</div>
								{/if}

								<!-- Secret key -->
								<div class="flex flex-col items-center gap-2 w-full max-w-sm">
									<span class="text-xs text-muted-foreground">If you can't scan the QR code, enter this key manually:</span>
									<div class="flex items-center gap-2 w-full">
										<code class="flex-1 rounded-md border bg-muted px-3 py-2 text-sm font-mono break-all">
											{enrollSecret}
										</code>
										<Button variant="outline" size="sm" onclick={copySecret}>
											{#if copiedSecret}
												<Check class="size-4" />
											{:else}
												<Copy class="size-4" />
											{/if}
										</Button>
									</div>
								</div>

								<!-- Verification code input -->
								<div class="flex flex-col gap-2 w-full max-w-xs">
									<Label for="verify-code">Verification code</Label>
									<Input
										id="verify-code"
										type="text"
										inputmode="numeric"
										maxlength={6}
										placeholder="------"
										bind:value={verificationCode}
										class="font-mono text-lg tracking-widest text-center"
									/>
									{#if verifyMut.isError}
										<p class="text-xs text-red-500">{verifyMut.error ?? "Verification failed"}</p>
									{/if}
								</div>

								<div class="flex items-center gap-2">
									<Button onclick={submitVerificationCode} disabled={verificationCode.replace(/\s/g, "").length !== 6 || verifyMut.isPending}>
										{verifyMut.isPending ? "Verifying..." : "Verify & Enable"}
									</Button>
									<Button variant="outline" onclick={() => { enrollStep = "idle"; enrollSecret = ""; enrollQrSvg = ""; verificationCode = ""; initialRecoveryCodes = []; }}>
										Cancel
									</Button>
								</div>
							</div>
						{:else}
							<!-- Success: show recovery codes -->
							<Card class="border-emerald-200 dark:border-emerald-900">
								<CardHeader>
									<div class="flex items-center gap-3">
										<ShieldCheck class="size-5 text-emerald-600" />
										<div>
											<CardTitle class="text-base">Two-Factor Authentication is now enabled</CardTitle>
											<CardDescription>
												Your account is now protected. Save these recovery codes in a safe place.
											</CardDescription>
										</div>
									</div>
								</CardHeader>
							</Card>

							<div class="grid grid-cols-2 sm:grid-cols-3 gap-2">
								{#each initialRecoveryCodes as code}
									<div class="rounded-md border bg-muted/50 px-3 py-2 font-mono text-sm">
										{code}
									</div>
								{/each}
							</div>

							<div class="flex items-center gap-2">
								<Button variant="outline" onclick={copyCodes}>
									{#if copiedCodes}
										<Check class="size-4 mr-1" />
										Copied
									{:else}
										<Copy class="size-4 mr-1" />
										Copy codes
									{/if}
								</Button>
								<Button variant="outline" onclick={downloadCodes}>
									<Download class="size-4 mr-1" />
									Download
								</Button>
								<Button onclick={() => { showRecoveryCodes = false; enrollStep = "idle"; enrollSecret = ""; enrollQrSvg = ""; verificationCode = ""; }}>
									Done
								</Button>
							</div>
						{/if}
					{/if}
				</div>
			{/if}
		</div>
	</Card>
</div>

<!-- Disable 2FA Dialog -->
<Dialog open={showDisableDialog} onOpenChange={(v) => showDisableDialog = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle class="flex items-center gap-2">
				<ShieldAlert class="size-5 text-red-600" />
				Disable Two-Factor Authentication
			</DialogTitle>
			<DialogDescription>
				This will remove the extra layer of security on your account. Are you sure?
			</DialogDescription>
		</DialogHeader>

		<div class="flex flex-col gap-3">
			<div class="flex flex-col gap-2">
				<Label for="disable-pw">Enter your password to confirm</Label>
				<Input
					id="disable-pw"
					type="password"
					bind:value={disablePassword}
					placeholder="Password, or a current code if you have none"
				/>
			</div>
			{#if disableMut.isError}
				<div class="flex flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950">
					<AlertTriangle class="size-4 text-red-600 dark:text-red-400" />
					<span class="text-sm text-red-600 dark:text-red-400">{disableMut.error ?? "Failed to disable 2FA"}</span>
				</div>
			{/if}
			<div class="flex items-center gap-2">
				<Button variant="destructive" onclick={handleDisable} disabled={!disablePassword || disableMut.isPending}>
					{disableMut.isPending ? "Disabling..." : "Disable 2FA"}
				</Button>
				<Button variant="outline" onclick={() => { showDisableDialog = false; disablePassword = ""; }}>
					Cancel
				</Button>
			</div>
		</div>
	</DialogContent>
</Dialog>

<!-- Regenerate Backup Codes Dialog -->
<Dialog open={showRegenerateDialog} onOpenChange={(v) => showRegenerateDialog = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Regenerate Backup Codes</DialogTitle>
			<DialogDescription>
				This will invalidate your current backup codes and generate new ones. Make sure to save the new codes.
			</DialogDescription>
		</DialogHeader>

		<div class="flex flex-col gap-3">
			<div class="flex flex-col gap-2">
				<Label for="regen-pw">Enter your password to confirm</Label>
				<Input
					id="regen-pw"
					type="password"
					bind:value={regeneratePassword}
					placeholder="Password, or a current code if you have none"
				/>
			</div>
			{#if regenerateMut.isError}
				<div class="flex flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950">
					<AlertTriangle class="size-4 text-red-600 dark:text-red-400" />
					<span class="text-sm text-red-600 dark:text-red-400">{regenerateMut.error ?? "Failed to generate backup codes"}</span>
				</div>
			{/if}
			<div class="flex items-center gap-2">
				<Button onclick={handleRegenerate} disabled={!regeneratePassword || regenerateMut.isPending}>
					{regenerateMut.isPending ? "Generating..." : "Generate new codes"}
				</Button>
				<Button variant="outline" onclick={() => { showRegenerateDialog = false; regeneratePassword = ""; }}>
					Cancel
				</Button>
			</div>
		</div>
	</DialogContent>
</Dialog>
