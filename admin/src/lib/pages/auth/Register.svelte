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
	import { authApi } from "$lib/api/client.js";
	import { AlertTriangle } from "lucide-svelte";

	// ---------------------------------------------------------------------------
	// Validation
	// ---------------------------------------------------------------------------

	const registerBaseSchema = z.object({
		name: z.string().min(1, "First name is required"),
		lastName: z.string().min(1, "Last name is required"),
		email: z
			.string()
			.min(1, "Email is required")
			.email("Email must be a valid email"),
		password: z
			.string()
			.min(1, "Password is required")
			.refine((p) => p.length >= 8, "Password must be at least 8 characters"),
		confirmPassword: z
			.string()
			.min(1, "Password is required")
			.refine((p) => p.length >= 8, "Password must be at least 8 characters"),
		// Printed once when the panel first started; only the first administrator needs it (IAM-037).
		setupToken: z.string(),
	});

	const registerSchema = registerBaseSchema.refine(
		(data) => data.password === data.confirmPassword,
		{
			message: "Passwords do not match",
			path: ["confirmPassword"],
		},
	);

	type RegisterValues = z.infer<typeof registerBaseSchema>;

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	let error: string | null = $state(null);
	let success = $state(false);
	let isRegisterLoading = $state(false);

	let formValues = $state<RegisterValues>({
		name: "",
		lastName: "",
		email: "",
		password: "",
		confirmPassword: "",
		setupToken: "",
	});
	let formErrors = $state<Partial<Record<keyof RegisterValues, string>>>({});
	let formTouched = $state<Partial<Record<keyof RegisterValues, boolean>>>({});

	// ---------------------------------------------------------------------------
	// Helpers
	// ---------------------------------------------------------------------------

	function validateField(field: keyof RegisterValues): string | undefined {
		if (field === "confirmPassword") {
			// Use full schema for cross-field validation
			const result = registerSchema.safeParse(formValues);
			if (!result.success) {
				const match = result.error.issues.find((i) => i.path[0] === field);
				if (match) return match.message;
			}
			return undefined;
		}
		const result = registerBaseSchema.shape[field].safeParse(formValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	function validateForm(): boolean {
		const result = registerSchema.safeParse(formValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof RegisterValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof RegisterValues;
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

	async function handleRegister(e: SubmitEvent) {
		e.preventDefault();
		if (!validateForm()) return;

		error = null;
		isRegisterLoading = true;
		const setupToken = formValues.setupToken.trim();
		try {
			await authApi.register({
				email: formValues.email,
				password: formValues.password,
				first_name: formValues.name,
				last_name: formValues.lastName,
				...(setupToken ? { setup_token: setupToken } : {}),
			});
			success = true;
			setTimeout(() => push("/"), 1500);
		} catch (err) {
			error = err instanceof Error ? err.message : "An error occurred";
		} finally {
			isRegisterLoading = false;
		}
	}
</script>

<svelte:head>
	<title>Setup the server — {branding.name}</title>
</svelte:head>

<OnboardingLayout>
	<!-- Heading -->
	<div class="flex flex-col items-center gap-4 w-full">
		<div class="flex items-center gap-2 text-2xl font-bold">
			<a
				href="#/"
				class="flex flex-row items-center gap-2"
				onclick={(e) => {
					e.preventDefault();
					push("/");
				}}
			>
				<Logo class="size-12" />
			</a>
			Setup the server
		</div>
		<CardDescription>
			Enter your email and password to setup the server
		</CardDescription>

		<div class="mx-auto w-full max-w-lg bg-transparent">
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
					<span class="text-sm text-green-600 dark:text-green-400">
						Registered successfully. Redirecting to login...
					</span>
				</div>
			{/if}

			<CardContent class="p-0">
				<form onsubmit={handleRegister} class="grid gap-4">
					<div class="space-y-4">
						<!-- First Name -->
						<div class="space-y-2">
							<Label for="reg-name">First Name</Label>
							<Input
								id="reg-name"
								placeholder="John"
								bind:value={formValues.name}
								onblur={() => {
									formTouched.name = true;
									formErrors.name = validateField("name");
								}}
							/>
							{#if formTouched.name && formErrors.name}
								<p class="text-sm text-destructive">{formErrors.name}</p>
							{/if}
						</div>

						<!-- Last Name -->
						<div class="space-y-2">
							<Label for="reg-lastName">Last Name</Label>
							<Input
								id="reg-lastName"
								placeholder="Doe"
								bind:value={formValues.lastName}
								onblur={() => {
									formTouched.lastName = true;
									formErrors.lastName = validateField("lastName");
								}}
							/>
							{#if formTouched.lastName && formErrors.lastName}
								<p class="text-sm text-destructive">{formErrors.lastName}</p>
							{/if}
						</div>

						<!-- Email -->
						<div class="space-y-2">
							<Label for="reg-email">Email</Label>
							<Input
								id="reg-email"
								type="email"
								placeholder="email@oxploy.com"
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
							<Label for="reg-password">Password</Label>
							<Input
								id="reg-password"
								type="password"
								placeholder="Password"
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
							<Label for="reg-confirmPassword">Confirm Password</Label>
							<Input
								id="reg-confirmPassword"
								type="password"
								placeholder="Password"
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

						<!-- Setup token: printed once when the panel first started -->
						<div class="space-y-2">
							<Label for="reg-setupToken">Setup token</Label>
							<Input
								id="reg-setupToken"
								placeholder="ABCDEF-GHIJKL-..."
								bind:value={formValues.setupToken}
							/>
							<p class="text-sm text-muted-foreground">
								Shown once in the panel log when it first started. Only the first administrator needs it.
							</p>
						</div>

						<Button class="w-full" type="submit" disabled={isRegisterLoading}>
							{isRegisterLoading ? "Registering..." : "Register"}
						</Button>
					</div>
				</form>

				<div class="flex flex-row justify-between flex-wrap">
					<div class="mt-4 flex flex-row justify-center gap-2 text-center text-sm">
						<span class="text-muted-foreground">Already have an account?</span>
						<a
							href="#/"
							class="text-muted-foreground hover:underline"
							onclick={(e) => {
								e.preventDefault();
								push("/");
							}}
						>
							Sign in
						</a>
					</div>

					<div class="mt-4 flex flex-row justify-center gap-2 text-sm">
						<span class="text-muted-foreground">Need help?</span>
						<a
							href="https://docs.oxploy.com"
							target="_blank"
							rel="noopener noreferrer"
							class="text-muted-foreground hover:underline"
						>
							Contact us
						</a>
					</div>
				</div>
			</CardContent>
		</div>
	</div>
</OnboardingLayout>
