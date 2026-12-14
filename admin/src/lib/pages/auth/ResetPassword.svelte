<script lang="ts">
	import { z } from "zod";
	import { push, router } from "svelte-spa-router";
	import { tokenFromLink } from "$lib/link-token";
	import OnboardingLayout from "$lib/layouts/OnboardingLayout.svelte";
	import { branding } from "$lib/stores/branding.svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import { Button } from "$lib/components/ui/button/index.js";
	import { CardContent, CardDescription } from "$lib/components/ui/card/index.js";
	import { Input } from "$lib/components/ui/input/index.js";
	import { Label } from "$lib/components/ui/label/index.js";
	import { passwordResetApi } from "$lib/api/client.js";
	import { AlertTriangle, CheckCircle } from "lucide-svelte";

	// ---------------------------------------------------------------------------
	// Validation
	// ---------------------------------------------------------------------------

	const resetBaseSchema = z.object({
		password: z.string().min(8, "Password must be at least 8 characters"),
		confirmPassword: z.string().min(1, "Please confirm your password"),
	});

	const resetSchema = resetBaseSchema.refine(
		(data) => data.password === data.confirmPassword,
		{
			message: "Passwords do not match",
			path: ["confirmPassword"],
		},
	);

	type ResetValues = z.infer<typeof resetBaseSchema>;

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	let error: string | null = $state(null);
	let success = $state(false);
	let isLoading = $state(false);

	let formValues = $state<ResetValues>({
		password: "",
		confirmPassword: "",
	});
	let formErrors = $state<Partial<Record<keyof ResetValues, string>>>({});
	let formTouched = $state<Partial<Record<keyof ResetValues, boolean>>>({});

	// ---------------------------------------------------------------------------
	// Helpers
	// ---------------------------------------------------------------------------

	function getToken(): string {
		return tokenFromLink(router.querystring ?? "", window.location.search);
	}

	function validateField(field: keyof ResetValues): string | undefined {
		if (field === "confirmPassword") {
			const result = resetSchema.safeParse(formValues);
			if (!result.success) {
				const match = result.error.issues.find((i) => i.path[0] === field);
				if (match) return match.message;
			}
			return undefined;
		}
		const result = resetBaseSchema.shape[field].safeParse(formValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	function validateForm(): boolean {
		const result = resetSchema.safeParse(formValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof ResetValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof ResetValues;
				if (!fieldErrors[field]) fieldErrors[field] = issue.message;
			}
			formErrors = fieldErrors;
			return false;
		}
		formErrors = {};
		return true;
	}

	// ---------------------------------------------------------------------------
	// Submit
	// ---------------------------------------------------------------------------

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (!validateForm()) return;

		const token = getToken();
		if (!token) {
			error = "Invalid or missing reset token. Please request a new password reset link.";
			return;
		}

		error = null;
		isLoading = true;
		try {
			await passwordResetApi.reset(token, formValues.password);
			success = true;
			setTimeout(() => push("/"), 2000);
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while resetting your password";
		} finally {
			isLoading = false;
		}
	}
</script>

<svelte:head>
	<title>Reset your password — {branding.name}</title>
</svelte:head>

<OnboardingLayout>
	<!-- Heading -->
	<div class="flex flex-col space-y-2 text-center">
		<h1 class="flex flex-row items-center justify-center gap-2 text-2xl font-semibold tracking-tight">
			<Logo class="size-12" />
			Reset your password
		</h1>
		<p class="text-sm text-muted-foreground">
			Enter your new password below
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
				Password reset successfully. Redirecting to sign in...
			</span>
		</div>
	{/if}

	<CardContent class="p-0">
		{#if !success}
			<form onsubmit={handleSubmit} class="space-y-4" id="reset-form">
				<!-- Password -->
				<div class="space-y-2">
					<Label for="reset-password">New password</Label>
					<Input
						id="reset-password"
						type="password"
						placeholder="Enter your new password"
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

				<!-- Confirm Password -->
				<div class="space-y-2">
					<Label for="reset-confirm">Confirm password</Label>
					<Input
						id="reset-confirm"
						type="password"
						placeholder="Confirm your new password"
						bind:value={formValues.confirmPassword}
						onblur={() => {
							formTouched.confirmPassword = true;
							formErrors.confirmPassword = validateField("confirmPassword");
						}}
					/>
					{#if formTouched.confirmPassword && formErrors.confirmPassword}
						<p class="text-sm text-destructive">{formErrors.confirmPassword}</p>
					{/if}
				</div>

				<Button class="w-full" type="submit" disabled={isLoading}>
					{isLoading ? "Resetting..." : "Reset password"}
				</Button>
			</form>
		{/if}

		<!-- Footer links -->
		<div class="flex flex-row justify-between flex-wrap">
			<div class="mt-4 flex flex-row justify-center gap-2 text-center text-sm">
				<a
					href="#/"
					class="text-muted-foreground hover:underline"
					onclick={(e) => {
						e.preventDefault();
						push("/");
					}}
				>
					Back to sign in
				</a>
			</div>

			<div class="mt-4 flex flex-row justify-center gap-2 text-sm">
				<a
					href="https://docs.oxploy.com"
					target="_blank"
					rel="noopener noreferrer"
					class="text-muted-foreground hover:underline"
				>
					Need help?
				</a>
			</div>
		</div>

		<div class="p-2"></div>
	</CardContent>
</OnboardingLayout>
