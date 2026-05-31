<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/cluster/show-cluster-settings.tsx
  //! (health check configuration panel extracted into a standalone card)
  //!
  //! Also references: dokploy/apps/dokploy/components/dashboard/application/advanced/cluster/swarm-forms/health-check-form.tsx

  Health check configuration panel for an application.
  Visual parity: matches Dokploy's cluster settings Card layout exactly —
  same Card with bg-background, same CardHeader with flex flex-row justify-between,
  same CardTitle "Health Check" with text-xl, same CardDescription, same AlertBlock
  with info type reminding user to redeploy, same CardContent wrapping the
  HealthCheckForm.

  Props:
    applicationId — the application to configure health checks for
-->
<script lang="ts">
	import Settings from "@lucide/svelte/icons/settings";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import HealthCheckForm from "$lib/components/application/HealthCheckForm.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface HealthCheckConfigProps {
		/** Application ID */
		applicationId: string;
	}

	let { applicationId }: HealthCheckConfigProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's ShowClusterSettings Card layout exactly.
  Card bg-background, CardHeader flex flex-row justify-between with title and
  optional settings button, CardContent flex flex-col gap-4 wrapping the form
  with an AlertBlock info reminder.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between">
		<div>
			<CardTitle class="text-xl">Health Check</CardTitle>
			<CardDescription>
				Configure Docker health check settings for the service.
			</CardDescription>
		</div>
		<Settings class="size-5 text-muted-foreground" />
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		<AlertBlock type="info">
			Please remember to click Redeploy after modifying the health check settings to
			apply the changes.
		</AlertBlock>
		<HealthCheckForm {applicationId} />
	</CardContent>
</Card>
