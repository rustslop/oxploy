<script lang="ts">
	import { z } from "zod";
	import { push, router } from "svelte-spa-router";
	import OnboardingLayout from "$lib/layouts/OnboardingLayout.svelte";
	import { branding } from "$lib/stores/branding.svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import { Button } from "$lib/components/ui/button/index.js";
	import { CardContent, CardDescription } from "$lib/components/ui/card/index.js";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
	} from "$lib/components/ui/dialog/index.js";
	import { Input } from "$lib/components/ui/input/index.js";
	import { Label } from "$lib/components/ui/label/index.js";
	import { authApi } from "$lib/api/client.js";
	import { requestOptions, signed } from "$lib/webauthn";
	import { AlertTriangle } from "lucide-svelte";

	// ---------------------------------------------------------------------------
	// Validation
	// ---------------------------------------------------------------------------

	const loginSchema = z.object({
		email: z.string().min(1, "Email is required").email("Email must be a valid email"),
		password: z.string().min(8, "Password must be at least 8 characters"),
	});

	type LoginValues = z.infer<typeof loginSchema>;

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	let view: "login" | "twofa" = $state(
		new URLSearchParams(router.querystring).has("second_factor") ? "twofa" : "login",
	);
	let error: string | null = $state(null);
	let isLoginLoading = $state(false);
	let isTwoFactorLoading = $state(false);
	let isBackupCodeLoading = $state(false);
	let passkeyEnabled = $state(false);
	let isPasskeyLoading = $state(false);
	let twoFactorCode = $state("");
	let isBackupCodeModalOpen = $state(false);
	let backupCode = $state("");

	// Login form state
	let loginEmail = $state("");
	let formValues = $state<LoginValues>({ email: "", password: "" });
	let formErrors = $state<Partial<Record<keyof LoginValues, string>>>({});
	let formTouched = $state<Partial<Record<keyof LoginValues, boolean>>>({});

	// ---------------------------------------------------------------------------
	// Helpers
	// ---------------------------------------------------------------------------

	// Where a sign-in goes: the page asked for with `?next=`, when it is a page of this app.
	// The access-gate return (P25.S03) is the one panel API path allowed:
	// it mints the gate handoff and sends the visitor back to the app, so
	// it takes a full navigation, not an SPA push.
	function whereTo(): string {
		const next = new URLSearchParams(router.querystring).get("next");
		if (next && next.startsWith("/api/v1/edge/gate-return")) {
			window.location.assign(next);
			return "/dashboard";
		}
		return next && next.startsWith("/") && !next.startsWith("//") ? next : "/dashboard";
	}

	// Sign-in with a passkey is offered where the instance has it on (IAM-021).
	authApi.passkeyStatus().then((status) => (passkeyEnabled = status.enabled)).catch(() => {});


	function validateField(field: keyof LoginValues): string | undefined {
		const result = loginSchema.shape[field].safeParse(formValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	function validateForm(): boolean {
		const result = loginSchema.safeParse(formValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof LoginValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof LoginValues;
				if (!fieldErrors[field]) fieldErrors[field] = issue.message;
			}
			formErrors = fieldErrors;
			return false;
		}
		formErrors = {};
		return true;
	}

	// ---------------------------------------------------------------------------
	// Login
	// ---------------------------------------------------------------------------

	async function handleLogin(e: SubmitEvent) {
		e.preventDefault();
		if (!validateForm()) return;

		error = null;
		isLoginLoading = true;
		try {
			const res = await authApi.login({
				email: formValues.email,
				password: formValues.password,
			});
			if (res.mfa_required) {
					loginEmail = formValues.email;
				twoFactorCode = "";
				view = "twofa";
				return;
			}
			push(res.mfa_enrollment_required ? "/dashboard/settings/2fa" : whereTo());
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while logging in";
		} finally {
			isLoginLoading = false;
		}
	}

	// ---------------------------------------------------------------------------
	// Passkey
	// ---------------------------------------------------------------------------

	// The passkeys of the account of the email typed above: the challenge names them, and the
	// browser asks for one.
	async function handlePasskey() {
		const email = formValues.email.trim();
		if (!email) {
			error = "Enter your email to sign in with a passkey";
			return;
		}
		error = null;
		isPasskeyLoading = true;
		try {
			const started = await authApi.passkeyLoginStart(email);
			const credential = await navigator.credentials.get({
				publicKey: requestOptions(started.options.publicKey),
			});
			if (!credential) throw new Error("No passkey was chosen");
			await authApi.passkeyLoginFinish({
				challenge_id: started.challenge_id,
				credential: signed(credential as PublicKeyCredential),
			});
			push(whereTo());
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while signing in with a passkey";
		} finally {
			isPasskeyLoading = false;
		}
	}

	// ---------------------------------------------------------------------------
	// 2FA
	// ---------------------------------------------------------------------------

	async function onTwoFactorSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (twoFactorCode.replace(/\s/g, "").length !== 6) {
			error = "Please enter a valid 6-digit code";
			return;
		}
		error = null;
		isTwoFactorLoading = true;
		try {
			await authApi.challenge2FA({ code: twoFactorCode.replace(/\s/g, ""), email: loginEmail || undefined });
			push(whereTo());
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while verifying 2FA code";
		} finally {
			isTwoFactorLoading = false;
		}
	}

	async function onBackupCodeSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (backupCode.trim().length < 8) {
			error = "Please enter a valid backup code";
			return;
		}
		error = null;
		isBackupCodeLoading = true;
		try {
			// J-7: the BE accepts recovery codes at POST /auth/2fa/challenge
			// (challenge_2fa tries TOTP first, then argon2-verifies recovery
			// codes) — there is no separate /challenge/backup route.
			await authApi.challenge2FA({ code: backupCode.trim(), email: loginEmail || undefined });
			push(whereTo());
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while verifying backup code";
		} finally {
			isBackupCodeLoading = false;
		}
	}

	function goBack() {
		view = "login";
		twoFactorCode = "";
		error = null;
	}

	function openBackupCodeModal() {
		backupCode = "";
		isBackupCodeModalOpen = true;
	}

	function closeBackupCodeModal() {
		isBackupCodeModalOpen = false;
		backupCode = "";
	}
</script>

<svelte:head>
	<title>Sign in — {branding.name}</title>
</svelte:head>

<OnboardingLayout>
	<!-- Heading -->
	<div class="flex flex-col space-y-2 text-center">
		<h1 class="flex flex-row items-center justify-center gap-2 text-2xl font-semibold tracking-tight">
			<Logo class="size-12" />
			Sign in
		</h1>
		<p class="text-sm text-muted-foreground">
			Enter your email and password to sign in
		</p>
	</div>

	<!-- Error banner -->
	{#if error}
		<div class="my-2 flex flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950">
			<AlertTriangle class="size-4 text-red-600 dark:text-red-400" />
			<span class="text-sm text-red-600 dark:text-red-400">{error}</span>
		</div>
	{/if}

	<CardContent class="p-0">
		{#if view === "login"}
			<!-- Login form -->
			<form onsubmit={handleLogin} class="space-y-4" id="login-form">
				<!-- Email -->
				<div class="space-y-2">
					<Label for="login-email">Email</Label>
					<Input
						id="login-email"
						placeholder="john@example.com"
						type="email"
						bind:value={formValues.email}
						onblur={() => {
							formTouched.email = true;
							formErrors.email = validateField("email");
						}}
					/>
					{#if formTouched.email && formErrors.email}
						<p class="text-sm text-destructive">{formErrors.email}</p>
					{/if}
				</div>

				<!-- Password -->
				<div class="space-y-2">
					<Label for="login-password">Password</Label>
					<Input
						id="login-password"
						type="password"
						placeholder="Enter your password"
						bind:value={formValues.password}
						onblur={() => {
							formTouched.password = true;
							formErrors.password = validateField("password");
						}}
					/>
					{#if formTouched.password && formErrors.password}
						<p class="text-sm text-destructive">{formErrors.password}</p>
					{/if}
				</div>

				<Button class="w-full" type="submit" disabled={isLoginLoading}>
					{isLoginLoading ? "Logging in..." : "Login"}
				</Button>
				{#if passkeyEnabled}
					<Button variant="outline" class="w-full" type="button" disabled={isPasskeyLoading} onclick={handlePasskey}>
						{isPasskeyLoading ? "Waiting for your passkey..." : "Sign in with a passkey"}
					</Button>
				{/if}
			</form>
		{:else}
			<!-- 2FA form -->
			<form
				onsubmit={onTwoFactorSubmit}
				class="space-y-4"
				id="two-factor-form"
				autoComplete="on"
			>
				<div class="flex flex-col gap-2">
					<Label for="totp-code">2FA Code</Label>
					<Input
						id="totp-code"
						name="totp"
						type="text"
						inputmode="numeric"
						autocomplete="one-time-code"
						maxlength={6}
						placeholder="------"
						bind:value={twoFactorCode}
						class="font-mono text-lg tracking-widest text-center"
					/>
					<CardDescription>
						Enter the 6-digit code from your authenticator app
					</CardDescription>
					<Button
						variant="link"
						onclick={openBackupCodeModal}
						class="mt-2 self-start text-sm text-muted-foreground hover:text-foreground"
					>
						Lost access to your authenticator app?
					</Button>
				</div>

				<div class="flex gap-4">
					<Button variant="outline" class="w-full" type="button" onclick={goBack}>
						Back
					</Button>
					<Button class="w-full" type="submit" disabled={isTwoFactorLoading}>
						{isTwoFactorLoading ? "Verifying..." : "Verify"}
					</Button>
				</div>
			</form>

			<!-- Backup code dialog -->
			<Dialog open={isBackupCodeModalOpen} onOpenChange={(v) => isBackupCodeModalOpen = v}>
				<DialogContent>
					<DialogHeader>
						<DialogTitle>Enter Backup Code</DialogTitle>
						<DialogDescription>
							Enter one of your backup codes to access your account
						</DialogDescription>
					</DialogHeader>

					<form onsubmit={onBackupCodeSubmit} class="space-y-4">
						<div class="flex flex-col gap-2">
							<Label>Backup Code</Label>
							<Input
								bind:value={backupCode}
								placeholder="Enter your backup code"
								class="font-mono"
							/>
							<CardDescription>
								Enter one of the backup codes you received when setting up 2FA
							</CardDescription>
						</div>

						<div class="flex gap-4">
							<Button variant="outline" class="w-full" type="button" onclick={closeBackupCodeModal}>
								Cancel
							</Button>
							<Button class="w-full" type="submit" disabled={isBackupCodeLoading}>
								{isBackupCodeLoading ? "Verifying..." : "Verify"}
							</Button>
						</div>
					</form>
				</DialogContent>
			</Dialog>
		{/if}

		<!-- Footer links -->
		<div class="flex flex-row justify-between flex-wrap">
			<div class="mt-4 flex flex-row justify-center gap-2 text-center text-sm">
				<a
					href="#/register"
					class="text-muted-foreground hover:underline"
					onclick={(e) => {
						e.preventDefault();
						push("/register");
					}}
				>
					Create an account
				</a>
			</div>

			<div class="mt-4 flex flex-row justify-center gap-2 text-sm">
				<a
					href="#/forgot-password"
					class="text-muted-foreground hover:underline"
					onclick={(e) => {
						e.preventDefault();
						push("/forgot-password");
					}}
				>
					Lost your password?
				</a>
			</div>
		</div>

		<div class="p-2"></div>
	</CardContent>
</OnboardingLayout>