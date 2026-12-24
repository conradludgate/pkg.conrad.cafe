import fs from "node:fs";
import path from "node:path";

const root = path.resolve(new URL("..", import.meta.url).pathname);
const lexiconDir = path.join(root, "lexicons");
const files = fs.readdirSync(lexiconDir).filter((file) => file.endsWith(".json"));
const lexicons = new Map();
const externalRefs = new Set(["com.atproto.repo.strongRef"]);

for (const file of files) {
  const fullPath = path.join(lexiconDir, file);
  const lexicon = JSON.parse(fs.readFileSync(fullPath, "utf8"));
  if (lexicon.lexicon !== 1 || typeof lexicon.id !== "string" || !lexicon.defs) {
    throw new Error(`${file}: invalid Lexicon envelope`);
  }
  lexicons.set(lexicon.id, lexicon);
}

const refs = [];
for (const [id, lexicon] of lexicons) {
  for (const [defName, def] of Object.entries(lexicon.defs)) {
    if (def.type === "record" && !["any", "tid"].includes(def.key)) {
      throw new Error(`${id}#${defName}: unsupported record key type ${def.key}`);
    }
    walk(def, (value) => {
      if (value?.type === "ref" && typeof value.ref === "string") {
        refs.push({ from: `${id}#${defName}`, ref: value.ref });
      }
      if (value?.type === "union" && Array.isArray(value.refs)) {
        for (const ref of value.refs) {
          if (typeof ref === "string") {
            refs.push({ from: `${id}#${defName}`, ref });
          }
        }
      }
    });
  }
}

for (const { from, ref } of refs) {
  const [targetId, targetDef = "main"] = ref.split("#");
  const id = targetId || from.split("#")[0];
  if (externalRefs.has(ref)) continue;
  if (!lexicons.has(id) || !Object.hasOwn(lexicons.get(id).defs, targetDef)) {
    throw new Error(`${from}: unresolved reference ${ref}`);
  }
}

console.log(`Validated ${files.length} Lexicons and ${refs.length} local and external references.`);

function walk(value, visit) {
  visit(value);
  if (!value || typeof value !== "object") return;
  for (const child of Object.values(value)) walk(child, visit);
}
