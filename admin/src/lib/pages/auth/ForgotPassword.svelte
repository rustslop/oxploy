<script lang="ts">
	import { z } from "zod";
	import { push } from "svelte-spa-router";
	import OnboardingLayout from "$lib/layouts/OnboardingLayout.svelte";
	import { branding } from "$lib/stores/branding.svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import { Button } from "$lib/components/ui/button/index.js";
	import { CardContent, CardDescription } from "$lib/components/ui/card/index.js";
	import { Input } from "$lib/components/ui/input/index.js";
	import { Label } from "$lib/components/ui/label/index.js";
	import { passwordResetApi } from "$lib/api/client.js";
	import { AlertTriangle, ArrowLeft, Mail } from "lucide-svelte";

	// ---------------------------------------------------------------------------
	// Validation
	// ---------------------------------------------------------------------------

	const forgotSchema = z.object({
		email: z.string().min(1, "Email is required").email("Email must be a valid email"),
	});

	type ForgotValues = z.infer<typeof forgotSchema>;

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	let error: string | null = $state(null);
	let success = $state(false);
	let isLoading = $state(false);

	let formValues = $state<ForgotValues>({ email: "" });
	let formErrors = $state<Partial<Record<keyof ForgotValues, string>>>({});
	let formTouched = $state<Partial<Record<keyof ForgotValues, boolean>>>({});

	// ---------------------------------------------------------------------------
	// Helpers
	// ---------------------------------------------------------------------------

	function validateField(field: keyof ForgotValues): string | undefined {
		const result = forgotSchema.shape[field].safeParse(formValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	function validateForm(): boolean {
		const result = forgotSchema.safeParse(formValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof ForgotValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof ForgotValues;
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

		error = null;
		isLoading = true;
		try {
			await passwordResetApi.request(formValues.email);
			success = true;
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred while requesting a password reset";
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
			Enter your email and we'll send you a reset link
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
			<Mail class="size-4 text-green-600 dark:text-green-400" />
			<span class="text-sm text-green-600 dark:text-green-400">
				Check your email for a reset link
			</span>
		</div>
	{/if}

	<CardContent class="p-0">
		{#if !success}
			<form onsubmit={handleSubmit} class="space-y-4" id="forgot-form">
				<!-- Email -->
				<div class="space-y-2">
					<Label for="forgot-email">Email</Label>
					<Input
						id="forgot-email"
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

				<Button class="w-full" type="submit" disabled={isLoading}>
					{isLoading ? "Sending..." : "Send reset link"}
				</Button>
			</form>
		{/if}

		<!-- Footer links -->
		<div class="flex flex-row justify-between flex-wrap">
			<div class="mt-4 flex flex-row justify-center gap-2 text-center text-sm">
				<a
					href="#/"
					class="text-muted-foreground hover:underline flex items-center gap-1"
					onclick={(e) => {
						e.preventDefault();
						push("/");
					}}
				>
					<ArrowLeft class="size-3" />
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
