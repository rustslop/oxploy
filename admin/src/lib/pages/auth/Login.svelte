<script lang="ts">
	let email = $state("");
	let password = $state("");

	async function handleSubmit(e: Event) {
		e.preventDefault();
		console.log("Login:", { email, password });
	}
</script>

<div class="flex min-h-screen items-center justify-center">
	<div class="w-full max-w-sm space-y-6">
		<div class="text-center">
			<h1 class="text-2xl font-bold">Oxploy</h1>
			<p class="text-sm text-muted-foreground">Sign in to your account</p>
		</div>

		<form onsubmit={handleSubmit} class="space-y-4">
			<div class="space-y-2">
				<label for="email" class="text-sm font-medium">Email</label>
				<input
					id="email"
					type="email"
					bind:value={email}
					placeholder="you@example.com"
					required
					class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm"
				/>
			</div>

			<div class="space-y-2">
				<label for="password" class="text-sm font-medium">Password</label>
				<input
					id="password"
					type="password"
					bind:value={password}
					placeholder="********"
					required
					class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm"
				/>
			</div>

			<button
				type="submit"
				class="w-full rounded-md bg-primary px-4 py-2 text-sm font-medium text-primary-foreground hover:bg-primary/90"
			>
				Sign in
			</button>
		</form>
	</div>
</div>
