<script lang="ts">
	import Logo from "$lib/components/shared/Logo.svelte";

	let { children }: { children: import("svelte").Snippet } = $props();
</script>

<div
	class="container relative flex min-h-svh w-full flex-col items-center justify-center lg:max-w-none lg:grid lg:grid-cols-2 lg:px-0"
>
	<!-- Left panel (hidden on mobile) -->
	<div
		class="relative hidden h-full flex-col p-10 text-primary dark:border-r lg:flex"
	>
		<div class="absolute inset-0 bg-muted"></div>
		<a href="/" class="relative z-20 flex items-center gap-4 text-lg font-medium text-primary">
			<Logo class="size-10" />
			Oxploy
		</a>
		<div class="relative z-20 mt-auto">
			<blockquote class="space-y-2">
				<p class="text-lg text-primary">
					&ldquo;The open-source PaaS you self-host.&rdquo;
				</p>
			</blockquote>
		</div>
	</div>

	<!-- Right panel — content -->
	<div class="w-full">
		<div class="mx-auto flex w-full max-w-lg flex-col justify-center space-y-6">
			{@render children()}
		</div>
	</div>
</div>
