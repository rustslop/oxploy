<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Separator } from "$lib/components/ui/separator";
	import { ssoApi } from "$lib/api/client";

	const providers = useQuery(() => ssoApi.listProviders());

	let started = $state(false);

	const WINDOW = "oxploy-sso-link";

	function submitPost(action: string, fields: { name: string; value: string }[]) {
		const form = document.createElement("form");
		form.method = "post";
		form.action = action;
		form.target = WINDOW;
		for (const field of fields) {
			const input = document.createElement("input");
			input.type = "hidden";
			input.name = field.name;
			input.value = field.value;
			form.appendChild(input);
		}
		document.body.appendChild(form);
		form.submit();
		form.remove();
	}

	const linkMut = useMutation(
		async ({ providerId, tab }: { providerId: string; tab: Window | null }) => {
			try {
				const answer = await ssoApi.startLink(providerId);
				if (!tab) throw new Error("The browser blocked the new tab. Allow pop-ups for this page and try again.");
				if (answer.binding === "post" && answer.action_url) {
					submitPost(answer.action_url, answer.fields ?? []);
				} else if (answer.redirect_url && /^https?:\/\//i.test(answer.redirect_url)) {
					tab.location.href = answer.redirect_url;
				} else {
					throw new Error("The provider gave no address to sign in at.");
				}
				started = true;
			} catch (e) {
				tab?.close();
				throw e;
			}
		},
	);

	function link(providerId: string) {
		started = false;
		linkMut.mutate({ providerId, tab: window.open("about:blank", WINDOW) });
	}
</script>

{#if providers.data?.length}
	<Separator />
	<div class="flex flex-col gap-3">
		<h2 class="text-sm font-semibold">Single sign-on</h2>
		<p class="text-xs text-muted-foreground">
			Signing in with a provider links it by itself only when the provider confirms your email, the email is in the
			provider's domain, you belong to its organization and you are not an administrator. Otherwise the sign-in is
			refused as "not linked": link it here once, while signed in. Linking replaces an identity you had at the same provider.
		</p>
		{#each providers.data as provider (provider.provider_id)}
			<div class="flex items-center justify-between gap-3 rounded-lg border px-4 py-2">
				<span class="text-sm">{provider.provider_id} <span class="text-xs text-muted-foreground">{provider.domain}</span></span>
				<Button variant="outline" size="sm" disabled={linkMut.isPending} onclick={() => link(provider.provider_id)}>Link my account</Button>
			</div>
		{/each}
		{#if started}
			<p role="status" class="text-sm text-muted-foreground">
				Sign in at the provider in the new tab. The identity is linked when that tab answers <code>"ok": true</code>; then close it.
			</p>
		{/if}
		{#if linkMut.isError}<p role="alert" class="text-sm text-destructive">{linkMut.error}</p>{/if}
	</div>
{/if}
