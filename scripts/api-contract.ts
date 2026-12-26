import { readFileSync } from "node:fs";
import { Ajv2020, type ValidateFunction } from "ajv/dist/2020.js";

type Operation = { responses: Record<string, { content?: Record<string, unknown> }> };
type Contract = { paths: Record<string, Record<string, Operation>> };
type Route = {
  operation: string;
  method: string;
  pattern: RegExp;
  responses: Operation["responses"];
};

const contractId = "https://yapper.invalid/openapi.json";
const contract = JSON.parse(
  readFileSync(new URL("../packages/api/openapi.json", import.meta.url), "utf8"),
) as Contract;
const ajv = new Ajv2020({
  strict: false,
  allErrors: true,
  formats: {
    int64: true,
    uuid: /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/i,
    "date-time": /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/,
  },
});
ajv.addSchema(contract, contractId);

const methods = new Set(["get", "post", "put", "patch", "delete"]);
const routes: Route[] = Object.entries(contract.paths).flatMap(([path, item]) =>
  Object.entries(item)
    .filter(([method]) => methods.has(method))
    .map(([method, { responses }]) => ({
      operation: `${method.toUpperCase()} ${path}`,
      method,
      pattern: new RegExp(`^${path.replaceAll(/\{[^}]+\}/g, "[^/]+")}$`),
      responses,
    })),
);
const validators = new Map<string, ValidateFunction>();
const answered = new Set<string>();

const pointer = (part: string) =>
  encodeURIComponent(part.replaceAll("~", "~0").replaceAll("/", "~1"));

/** Throws when a public API response differs from `packages/api/openapi.json`. */
export const checkResponse = (method: string, url: string, status: number, data: unknown) => {
  const path = url.split("?")[0]!;
  if (!path.startsWith("/api/v1/")) return;
  const route = routes.find(
    (item) => item.method === method.toLowerCase() && item.pattern.test(path),
  );
  if (!route) throw new Error(`${method} ${path} is not in the API contract`);
  const response = String(status) in route.responses ? String(status) : "default";
  // `default` describes errors, so an undocumented success must not pass as one.
  if (response === "default" && status < 400)
    throw new Error(`${route.operation} answered an undocumented ${status}`);
  const content = route.responses[response]?.content;
  if (content && !("application/json" in content)) {
    // The contract describes a file only as bytes, so its caller compares them.
    if (data !== null) throw new Error(`${route.operation} answered JSON instead of a file`);
    answered.add(route.operation);
    return;
  }
  const [verb, template] = route.operation.split(" ") as [string, string];
  const reference = ["paths", template, verb.toLowerCase(), "responses", response]
    .concat("content", "application/json", "schema")
    .map(pointer)
    .join("/");
  let validate = validators.get(reference);
  if (!validate) {
    validate = ajv.compile({ $ref: `${contractId}#/${reference}` });
    validators.set(reference, validate);
  }
  if (!validate(data))
    throw new Error(
      `${route.operation} ${status} differs from the API contract: ${ajv.errorsText(validate.errors)}`,
    );
  if (status < 400) answered.add(route.operation);
};

const validateEvent = ajv.compile({ $ref: `${contractId}#/components/schemas/Event` });

/** Throws when an event of the live stream differs from `packages/api/openapi.json`. */
export const checkEvent = (event: unknown) => {
  if (!validateEvent(event))
    throw new Error(
      `the event differs from the API contract: ${ajv.errorsText(validateEvent.errors)}`,
    );
};

/** Reports which operations returned a checked success. */
export const contractCoverage = () => ({
  checked: answered.size,
  missing: routes.map((route) => route.operation).filter((operation) => !answered.has(operation)),
});
