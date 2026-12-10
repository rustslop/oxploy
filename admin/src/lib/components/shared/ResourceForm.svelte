<script lang="ts" module>
	/** What one field of a `ResourceForm` holds. A number field holds `null` while its input is empty. */
	export type FormValue = string | number | boolean | string[] | null;

	/** The names of the fields of `Values` that hold a `T`. */
	type Names<Values, T> = {
		[Name in keyof Values]-?: NonNullable<Values[Name]> extends T ? Name : never;
	}[keyof Values] &
		string;

	type Base = {
		label: string;
		/** A line under the field. */
		help?: string;
		/** The form cannot be submitted while the field is empty. */
		required?: boolean;
	};

	export type Option = { value: string; label: string };

	/**
	 * One field of a `ResourceForm`. `name` is the key of its value, and the name the API's
	 * problem+json answer gives when it refuses the field, so that the reason shows under the field.
	 */
	export type Field<Values> =
		| (Base & { kind: "text"; name: Names<Values, string>; placeholder?: string })
		| (Base & { kind: "secret"; name: Names<Values, string>; placeholder?: string })
		| (
				Base & {
					kind: "number";
					name: Names<Values, number>;
					placeholder?: string;
					min?: number;
					max?: number;
					step?: number;
				}
			)
		| (Base & { kind: "toggle"; name: Names<Values, boolean> })
		| (Base & { kind: "select"; name: Names<Values, string>; options: readonly Option[]; placeholder?: string })
		| (Base & { kind: "code"; name: Names<Values, string>; placeholder?: string })
		| (Base & { kind: "color"; name: Names<Values, string> })
		| (Base & { kind: "list"; name: Names<Values, string[]>; placeholder?: string });
</script>

<script lang="ts" generics="Values extends object">
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";

	let {
		fields,
		values = $bindable(),
		title,
		description,
		submitLabel = "Save",
		pendingLabel,
		cancelLabel = "Cancel",
		loading = false,
		pending = false,
		disabled = false,
		error = null,
		fieldErrors = {},
		onsubmit,
		oncancel,
		class: className,
	}: {
		fields: Field<Values>[];
		/** Each field reads and writes its value under its name. */
		values: Values;
		title?: string;
		description?: string;
		submitLabel?: string;
		/** The label of the submit button while the form is sent; `submitLabel` and an ellipsis when left out. */
		pendingLabel?: string;
		cancelLabel?: string;
		/** What is edited is still being read: the fields are left out until it has arrived. */
		loading?: boolean;
		/** The form is being sent: nothing can be edited or sent again meanwhile. */
		pending?: boolean;
		disabled?: boolean;
		/** Why the API refused the form. It is shown only when the answer named no field of this form. */
		error?: string | null;
		/** The `errors` of the API's problem+json answer: each refused field and the reasons it gives. */
		fieldErrors?: Record<string, string[]>;
		onsubmit?: (values: Values) => void;
		/** Given, the form has a Cancel button that calls it. */
		oncancel?: () => void;
		class?: string;
	} = $props();

	const formId = $props.id();

	/** The event of a text area that changed, with its element typed. */
	type TextChange = Event & { currentTarget: HTMLTextAreaElement };

	/** The values by field name: the one place the typed `Values` are opened by a field's name. */
	function model(): Record<string, FormValue> {
		return values as unknown as Record<string, FormValue>;
	}

	function text(name: string): string {
		const value = model()[name];
		return typeof value === "string" ? value : "";
	}

	function isEmpty(value: FormValue | undefined): boolean {
		return value === null || value === undefined || value === "" || (Array.isArray(value) && value.length === 0);
	}

	const incomplete = $derived(fields.some((field) => field.required && isEmpty(model()[field.name])));
	const refused = $derived(fields.filter((field) => fieldErrors[field.name]?.length));

	/** The text of each list field as it is typed, which keeps the empty line a new entry is started on. */
	let listText = $state<Record<string, string>>({});

	function listOf(name: string): string[] {
		const list = model()[name];
		return Array.isArray(list) ? list : [];
	}

	function readList(text: string): string[] {
		return text.split("\n").map((line) => line.trim()).filter(Boolean);
	}

	function sameList(a: string[], b: string[]): boolean {
		return a.length === b.length && a.every((entry, i) => entry === b[i]);
	}

	// A list field shows its own text while it is typed, and the text of its value when the page
	// sets the value, as it does when the form is cleared or opens on another resource.
	$effect(() => {
		for (const field of fields) {
			if (field.kind !== "list") continue;
			const entries = listOf(field.name);
			const typed = listText[field.name];
			if (typed === undefined || !sameList(readList(typed), entries)) {
				listText[field.name] = entries.join("\n");
			}
		}
	});
</script>

<form
	class="flex min-w-0 flex-col gap-4 {className}"
	onsubmit={(event) => {
		event.preventDefault();
		onsubmit?.(values);
	}}
>
	{#if title}
		<h2 class="text-sm font-semibold">{title}</h2>
	{/if}
	{#if description}
		<p class="text-sm text-muted-foreground">{description}</p>
	{/if}
	{#if loading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else}
		<fieldset disabled={disabled || pending} class="flex min-w-0 flex-col gap-4">
			{#each fields as field (field.name)}
				{@const id = `${formId}-${field.name}`}
				{@const messages = fieldErrors[field.name] ?? []}
				{@const invalid = messages.length > 0 || undefined}
				<div class="flex flex-col gap-2">
					{#if field.kind === "toggle"}
						<Label class="font-normal" for={id}>
							<input
								id={id}
								type="checkbox"
								class="accent-primary"
								checked={model()[field.name] === true}
								onchange={(event) => (model()[field.name] = event.currentTarget.checked)}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							/>
							{field.label}
						</Label>
					{:else}
						<Label for={id}>{field.label}</Label>
						{#if field.kind === "select"}
							<select
								id={id}
								class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 w-full min-w-0 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm"
								value={text(field.name)}
								onchange={(event) => (model()[field.name] = event.currentTarget.value)}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							>
								{#if field.placeholder}
									<option value="">{field.placeholder}</option>
								{/if}
								{#each field.options as option (option.value)}
									<option value={option.value}>{option.label}</option>
								{/each}
							</select>
						{:else if field.kind === "number"}
							<Input
								id={id}
								type="number"
								placeholder={field.placeholder}
								min={field.min}
								max={field.max}
								step={field.step}
								value={model()[field.name] ?? ""}
								oninput={(event) => {
									const number = event.currentTarget.valueAsNumber;
									model()[field.name] = Number.isNaN(number) ? null : number;
								}}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							/>
						{:else if field.kind === "color"}
							<div class="flex items-center gap-2">
								<Input
									id={id}
									type="color"
									class="w-10 px-1"
									value={text(field.name).toLowerCase()}
									oninput={(event) => (model()[field.name] = event.currentTarget.value)}
									aria-invalid={invalid}
									aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
								/>
								<span class="font-mono text-xs text-muted-foreground">{text(field.name)}</span>
							</div>
						{:else if field.kind === "code"}
							<Textarea
								id={id}
								class="min-h-[120px] font-mono text-xs"
								placeholder={field.placeholder}
								spellcheck="false"
								value={text(field.name)}
								oninput={(event: TextChange) => (model()[field.name] = event.currentTarget.value)}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							/>
						{:else if field.kind === "list"}
							<Textarea
								id={id}
								class="min-h-[80px]"
								placeholder={field.placeholder}
								value={listText[field.name] ?? listOf(field.name).join("\n")}
								oninput={(event: TextChange) => {
									listText[field.name] = event.currentTarget.value;
									model()[field.name] = readList(event.currentTarget.value);
								}}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							/>
						{:else}
							<Input
								id={id}
								type={field.kind === "secret" ? "password" : "text"}
								placeholder={field.placeholder}
								autocomplete={field.kind === "secret" ? "new-password" : undefined}
								value={text(field.name)}
								oninput={(event) => (model()[field.name] = event.currentTarget.value)}
								aria-invalid={invalid}
								aria-describedby={messages.length > 0 ? `${id}-error` : undefined}
							/>
						{/if}
					{/if}
					{#if field.help}
						<p class="text-xs text-muted-foreground">{field.help}</p>
					{/if}
					{#if messages.length > 0}
						<p id={`${id}-error`} class="text-xs text-destructive">{messages.join(" ")}</p>
					{/if}
				</div>
			{/each}
		</fieldset>
	{/if}
	{#if error && refused.length === 0}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}
	<div class="flex items-center gap-2">
		<Button type="submit" disabled={disabled || loading || pending || incomplete}>
			{pending ? pendingLabel ?? `${submitLabel}…` : submitLabel}
		</Button>
		{#if oncancel}
			<Button variant="outline" onclick={oncancel} disabled={pending}>{cancelLabel}</Button>
		{/if}
	</div>
</form>
