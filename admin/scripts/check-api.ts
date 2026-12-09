/**
 * The contract between the admin's client and the panel's API (TST-008, P16.S02).
 *
 * `bun run build` runs this before `vite build`, and it fails the build when:
 *
 * 1. `src/lib/api` calls a route the panel does not serve. The routes are the `operations`
 *    table of `generated.ts`, which `just gen-api` prints from the OpenAPI document the
 *    panel builds from its handlers, so the list cannot drift from the router.
 * 2. The client reads a field the API no longer sends. Where the document types the body an
 *    operation answers with, every field of the type the client declares for that call has
 *    to be one of its fields: a field renamed in the backend is missing here.
 *
 * Whether `generated.ts` itself is out of date is checked by `just gen-api && git diff
 * --exit-code admin/src/lib/api/generated.ts` in CI, which needs the panel built.
 */
import ts from "typescript";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";

const LIB = resolve(process.cwd(), "src/lib/api");
const GENERATED = "generated.ts";
/** The functions of `client.ts` that take a path and the type the caller gives them. */
const FETCHERS = new Set(["apiFetch", "apiFetchRaw", "apiFetchList"]);
/** Marks a `${...}` of a client's path: one path segment, of any name. */
const PARAM = "\u0000";

/**
 * The expressions the client builds the first segment of a path with, with why: the segment
 * is not written out, so the rest of the path is what is checked. An expression the client no
 * longer starts a path with fails the check, so the list only shrinks.
 */
const DYNAMIC_FIRST: { first: string; why: string }[] = [
	{ first: "prefix", why: "one client for every database engine" },
	{ first: "type", why: "one client for every git provider type" },
];

/**
 * The fields a type of the client declares and the API does not send, as they were when this
 * check began (2026-12-09). Each is a bug: the page reads `undefined` where the field was
 * (UI-028). An entry whose type declares none of its fields any more, or a field it does not
 * list, fails the check: fix the type, then delete the field or the entry.
 */
const KNOWN_FIELDS: { type: string; fields: string[]; why: string }[] = [
	{ type: "Invitation", fields: ["created_at"], why: "GET /organizations/{id}/invitations sends no created_at." },
	{ type: "Application", fields: ["build_secrets"], why: "ApplicationResponse sends build_args and no build_secrets." },
	{ type: "Compose", fields: ["project_id"], why: "ComposeResponse names the environment and not its project." },
	{ type: "Deployment", fields: ["is_preview_deployment"], why: "the API names the field is_preview." },
	{
		type: "Server",
		fields: ["description", "app_name", "server_status", "ssh_key_id", "docker_path", "docker_version", "containers_count", "images_count", "swarm_active", "last_connected_at"],
		why: "ServerResponse sends a third of what the Servers page reads.",
	},
	{ type: "Schedule", fields: ["description"], why: "ScheduleResponse sends no description." },
	{ type: "Backup", fields: ["service_id", "created_at", "updated_at"], why: "BackupResponse names its service by app_name and service_type alone." },
	{ type: "Registry", fields: ["created_at"], why: "the registry answer sends no created_at." },
	{ type: "Certificate", fields: ["certificate_type", "expires_at", "created_at"], why: "the certificate answer holds paths and ids alone." },
	{ type: "{ deploymentId?: string }", fields: ["deploymentId"], why: "the API names the field deployment_id." },
	{ type: "{ nodes: number; managers: number; workers: number }", fields: ["nodes"], why: "GET /cluster/status counts managers and workers." },
];

type Lookup = (name: string) => ts.TypeNode | null | undefined;

function parse(name: string, text: string): ts.SourceFile {
	return ts.createSourceFile(name, text, ts.ScriptTarget.ESNext, true);
}

/** Every node of `file`, in depth-first order: `ts.forEachChild` alone reads one level. */
function walk(node: ts.Node, visit: (node: ts.Node) => void): void {
	visit(node);
	ts.forEachChild(node, (child) => walk(child, visit));
}

/** The `.ts` files under `dir`, but `generated.ts` and the tests. */
function sources(dir: string, out: string[] = []): string[] {
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const path = join(dir, entry.name);
		if (entry.isDirectory()) {
			if (entry.name !== "__tests__") sources(path, out);
		} else if (entry.name.endsWith(".ts") && entry.name !== GENERATED) {
			out.push(path);
		}
	}
	return out;
}

/** The name of a member of an object type, without its quotes. */
function nameOf(node: ts.Node): string | null {
	if (ts.isIdentifier(node)) return node.text;
	if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
	return null;
}

interface Operation {
	request: string | null;
	response: string | null;
}

function literalBody(object: ts.ObjectLiteralExpression, key: string): string | null {
	for (const member of object.properties) {
		if (!ts.isPropertyAssignment(member) || nameOf(member.name) !== key) continue;
		return ts.isStringLiteral(member.initializer) ? member.initializer.text : null;
	}
	return null;
}

/** The `operations` table and the named object types of `generated.ts`, read from its syntax. */
function readGenerated(file: ts.SourceFile): { operations: Map<string, Operation>; schemas: Map<string, ts.TypeNode> } {
	const operations = new Map<string, Operation>();
	const schemas = new Map<string, ts.TypeNode>();
	walk(file, (node) => {
		if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.name.text === "operations") {
			for (const entry of ts.isObjectLiteralExpression(node.initializer) ? node.initializer.properties : []) {
				if (ts.isPropertyAssignment(entry) && ts.isObjectLiteralExpression(entry.initializer)) {
					operations.set(entry.name.getText(file).replace(/^"|"$/g, ""), {
						request: literalBody(entry.initializer, "request"),
						response: literalBody(entry.initializer, "response"),
					});
				}
			}
		}
		if (ts.isInterfaceDeclaration(node) && node.name.text === "components") {
			for (const member of node.members) {
				if (!ts.isPropertySignature(member) || nameOf(member.name) !== "schemas" || !member.type || !ts.isTypeLiteralNode(member.type)) continue;
				for (const schema of member.type.members) {
					if (ts.isPropertySignature(schema) && schema.type && nameOf(schema.name)) {
						schemas.set(nameOf(schema.name) as string, schema.type);
					}
				}
			}
		}
	});
	return { operations, schemas };
}

/** `text`, the TypeScript type of a body in `operations`, as syntax. */
function parseType(text: string): ts.TypeNode | null {
	const statement = parse("type.ts", `type __T = ${text};`).statements[0];
	return ts.isTypeAliasDeclaration(statement) ? statement.type : null;
}

/**
 * The fields of the object type `node`, or `null` where nothing can be held to the caller: a
 * type with an index signature, a union of different shapes, or one this does not follow.
 */
function fieldsOf(node: ts.TypeNode, lookup: Lookup, seen = new Set<string>()): string[] | null {
	if (ts.isParenthesizedTypeNode(node) || ts.isTypeOperatorNode(node)) {
		return fieldsOf(node.type, lookup, seen);
	}
	if (ts.isTypeLiteralNode(node) || ts.isInterfaceDeclaration(node)) {
		const fields: string[] = [];
		for (const member of node.members) {
			if (ts.isIndexSignatureDeclaration(member)) return null;
			const name = nameOf(member.name);
			if (name) fields.push(name);
		}
		return fields;
	}
	if (ts.isArrayTypeNode(node)) return fieldsOf(node.elementType, lookup, seen);
	if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName)) {
		const name = node.typeName.text;
		if (node.typeArguments?.length || seen.has(name)) return null;
		const target = lookup(name);
		if (!target) return null;
		seen.add(name);
		return fieldsOf(target, lookup, seen);
	}
	if (ts.isUnionTypeNode(node)) {
		const rest = node.types.filter((part) => {
			const bare = ts.isParenthesizedTypeNode(part) ? part.type : part;
			return !(ts.isLiteralTypeNode(bare) && bare.literal.kind === ts.SyntaxKind.NullKeyword) && bare.kind !== ts.SyntaxKind.UndefinedKeyword;
		});
		return rest.length === 1 ? fieldsOf(rest[0], lookup, seen) : null;
	}
	return null;
}

/** The type of the property `key` of the object type `node`, where it has one. */
function propertyOf(node: ts.TypeNode, lookup: Lookup, key: string, seen = new Set<string>()): ts.TypeNode | null {
	if (ts.isParenthesizedTypeNode(node)) return propertyOf(node.type, lookup, key, seen);
	if (ts.isTypeLiteralNode(node) || ts.isInterfaceDeclaration(node)) {
		for (const member of node.members) {
			if ((ts.isPropertySignature(member) || ts.isPropertyDeclaration(member)) && member.type && nameOf(member.name) === key) {
				return member.type;
			}
		}
		return null;
	}
	if (ts.isTypeReferenceNode(node) && ts.isIdentifier(node.typeName) && !node.typeArguments?.length) {
		const name = node.typeName.text;
		if (seen.has(name)) return null;
		const target = lookup(name);
		if (!target) return null;
		seen.add(name);
		return propertyOf(target, lookup, key, seen);
	}
	return null;
}

/** The path a call makes: its segments, a `${...}` marked, and the expression its first segment is built from, where one is. */
function pathOf(node: ts.Expression): { segments: string[]; first: string | null } | null {
	const tokens: (string | null)[] = [];
	let first: string | null = null;
	if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
		tokens.push(node.text);
	} else if (ts.isTemplateExpression(node)) {
		tokens.push(node.head.text);
		node.templateSpans.forEach((span, at) => {
			if (node.head.text === "/" && at === 0) first = span.expression.getText();
			tokens.push(null);
			tokens.push(span.literal.text);
		});
	} else {
		return null;
	}
	let path = "";
	let inQuery = false;
	for (const token of tokens) {
		if (token === null) {
			if (!inQuery) path += PARAM;
			continue;
		}
		const query = token.indexOf("?");
		if (query >= 0) {
			path += token.slice(0, query);
			inQuery = true;
		} else if (!inQuery) {
			path += token;
		}
	}
	const segments = path.split("/").filter(Boolean);
	return segments.length > 0 ? { segments, first: segments[0] === PARAM ? first : null } : null;
}

/** The method a call asks for: `null` where its options are not written out. */
function methodOf(options: ts.Expression | undefined): string | null {
	if (options === undefined) return "GET";
	if (!ts.isObjectLiteralExpression(options)) return null;
	for (const member of options.properties) {
		if (!ts.isPropertyAssignment(member) || nameOf(member.name) !== "method") continue;
		return ts.isStringLiteral(member.initializer) ? member.initializer.text.toUpperCase() : null;
	}
	return "GET";
}

/**
 * How well the call is the route `key` (`METHOD /a/{id}`): -1 where it is not, and else the
 * number of its `${...}` that land on a parameter of the route, so that `/applications/${id}`
 * is `GET /applications/{id}` and not `GET /applications/search`.
 *
 * A segment the client writes out is that segment, or any parameter of the route. A whole
 * segment inside `${...}` is any segment. A segment that only ends in `${...}`, as
 * `/projects${params}` where the parameter is the query string, is the text before it.
 */
function routeMatch(key: string, method: string | null, path: string[]): number {
	const space = key.indexOf(" ");
	if (method && method !== key.slice(0, space).toUpperCase()) return -1;
	const route = key.slice(space + 1).split("/").filter(Boolean);
	if (route.length !== path.length) return -1;
	let score = 0;
	for (const [i, segment] of route.entries()) {
		const whole = path[i] === PARAM;
		const written = path[i].replace(PARAM, "");
		const routeParameter = segment.startsWith("{");
		if (!(whole || routeParameter || (path[i].includes(PARAM) ? segment.startsWith(written) : segment === written))) {
			return -1;
		}
		if (whole && routeParameter) score += 1;
	}
	return score;
}

/** The types the client files declare by name, without type parameters of their own. */
function declaredTypes(files: ts.SourceFile[]): Map<string, ts.TypeNode> {
	const types = new Map<string, ts.TypeNode>();
	for (const file of files) {
		for (const statement of file.statements) {
			if (ts.isInterfaceDeclaration(statement)) types.set(statement.name.text, statement);
			else if (ts.isTypeAliasDeclaration(statement) && !statement.typeParameters) {
				types.set(statement.name.text, statement.type);
			}
		}
	}
	return types;
}

/** The fields in quotes, as a list. */
function quoted(fields: string[]): string {
	const named = fields.map((field) => `"${field}"`);
	return named.length > 1 ? `${named.slice(0, -1).join(", ")} and ${named[named.length - 1]}` : named.join("");
}

function main(): number {
	let generated: string;
	try {
		generated = readFileSync(join(LIB, GENERATED), "utf8");
	} catch {
		console.error(`check-api: ${GENERATED} is missing: run \`just gen-api\`.`);
		return 1;
	}
	if (!generated.includes("Generated by `just gen-api`")) {
		console.error(`check-api: ${GENERATED} is not what \`just gen-api\` prints.`);
		return 1;
	}
	const { operations, schemas } = readGenerated(parse(GENERATED, generated));
	if (operations.size === 0 || schemas.size === 0) {
		console.error(`check-api: ${GENERATED} holds no operations or no schemas.`);
		return 1;
	}
	const files = sources(LIB).map((path) => parse(path, readFileSync(path, "utf8")));
	const declared = declaredTypes(files);
	const apiTypes: Lookup = (name) => schemas.get(name);
	const keys = [...operations.keys()];
	const problems: string[] = [];
	const dynamicUsed = new Set<string>();
	const knownUsed = new Set<string>();
	const knownWhole = new Set<string>();
	let calls = 0;
	let held = 0;

	for (const file of files) {
		const place = (node: ts.Node) =>
			`${relative(process.cwd(), file.fileName)}:${file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1}`;
		const inListHelper = (node: ts.Node): boolean => {
			for (let parent = node.parent; parent; parent = parent.parent) {
				if (ts.isFunctionDeclaration(parent) && parent.name?.text === "apiFetchList") return true;
			}
			return false;
		};
		const visit = (node: ts.Node): void => {
			if (!ts.isCallExpression(node) || !ts.isIdentifier(node.expression) || !FETCHERS.has(node.expression.text)) {
				ts.forEachChild(node, visit);
				return;
			}
			const fetcher = node.expression.text;
			const pathNode = node.arguments[0];
			const typeNode = node.typeArguments?.[0];
			if (pathNode) {
				calls += 1;
				const call = `${fetcher}(${pathNode.getText(file)})`;
				const at = `${place(node)} ${call}`;
				const type = typeNode?.getText(file) ?? "";
				const path = pathOf(pathNode);
				if (!path) {
					if (!inListHelper(node)) {
						problems.push(`${at}: the path is not written out, so no route can be named for it. Write it out.`);
					}
				} else {
					const method = methodOf(node.arguments[1]);
					if (path.first) {
						dynamicUsed.add(path.first);
						if (!DYNAMIC_FIRST.some((entry) => entry.first === path.first)) {
							problems.push(`${at}: the first segment of the path is \`${path.first}\`, so the route cannot be named. Write it out, or list the expression in DYNAMIC_FIRST with why.`);
						}
					}
					const route = keys
						.map((key) => ({ key, score: routeMatch(key, method, path.segments) }))
						.filter((match) => match.score >= 0)
						.sort((a, b) => b.score - a.score)[0]?.key;
					if (!route) {
						problems.push(`${at}: the panel serves no such route.`);
					} else if (typeNode && method && !path.first && operations.get(route)?.response) {
						const response = parseType(operations.get(route)?.response ?? "");
						const body = fetcher === "apiFetchList" && response ? (propertyOf(response, apiTypes, "data") ?? response) : response;
						const sent = body ? fieldsOf(body, apiTypes) : null;
						const read = fieldsOf(typeNode, (name) => declared.get(name));
						if (sent?.length && read) {
							held += 1;
							const extra = read.filter((field) => !sent.includes(field));
							const known = KNOWN_FIELDS.find((entry) => entry.type === type);
							if (extra.length === 0) {
								if (known) knownWhole.add(known.type);
							} else if (!known) {
								problems.push(`${at}: the client declares ${quoted(extra)}, which the answer of ${route} does not have (${sent.join(", ")}).`);
							} else {
								knownUsed.add(known.type);
								const news = extra.filter((field) => !known.fields.includes(field));
								const stale = known.fields.filter((field) => !extra.includes(field));
								if (news.length > 0) {
									problems.push(`${at}: the client declares ${quoted(news)}, which the answer of ${route} does not have (${sent.join(", ")}).`);
								}
								if (stale.length > 0) {
									problems.push(`${at}: KNOWN_FIELDS still lists ${quoted(stale)} for ${type}, which the client no longer declares.`);
								}
							}
						}
					}
				}
			}
			ts.forEachChild(node, visit);
		};
		visit(file);
	}

	for (const entry of DYNAMIC_FIRST) {
		if (!dynamicUsed.has(entry.first)) problems.push(`DYNAMIC_FIRST lists \`${entry.first}\`, which no path starts with any more: delete the entry.`);
	}
	for (const entry of KNOWN_FIELDS) {
		if (!knownUsed.has(entry.type) && knownWhole.has(entry.type)) {
			problems.push(`KNOWN_FIELDS lists ${entry.type}, every field of which the API now sends: delete the entry.`);
		}
	}
	for (const problem of problems) console.error(`check-api: ${problem}`);
	if (problems.length > 0) {
		console.error(`check-api: ${problems.length} problem${problems.length === 1 ? "" : "s"} between the client and the API.`);
		return 1;
	}
	console.log(`check-api: ${calls} calls, ${held} held to the fields the API sends; every route written out is one the panel serves.`);
	return 0;
}

process.exit(main());
