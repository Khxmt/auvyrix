/** Turns the curated MilkDrop presets into modules, at build time.
 *
 *  A preset carries its per-frame maths as JavaScript in strings, and
 *  Butterchurn compiles a string it is given with `new Function`. The CSP
 *  forbids that (`script-src 'self'`) and is not going to be widened for a
 *  background, so the strings are made into real functions here instead:
 *  Butterchurn leaves a preset alone when its equations already are.
 *
 *  That makes somebody's preset into shipped code, so it is held to what a
 *  preset needs. Every equation is parsed, and one that names anything beyond
 *  its own variable object, `Math` and Butterchurn's helpers fails the build.
 *  Nothing from the package is ever run here.
 *
 *  Which presets, and who wrote them, is `src/lib/visualizer/presets.json`. */

import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { parse } from 'acorn';

/** The functions Butterchurn puts on `window` for equations to call. */
const HELPERS = new Set([
  'sqr', 'sqrt', 'log10', 'sign', 'rand', 'randint', 'bnot', 'pow', 'div', 'mod', 'bitor',
  'bitand', 'sigmoid', 'bor', 'band', 'equal', 'above', 'below', 'ifcond', 'memcpy'
]);

/** The ways from an ordinary object to the global one. */
const FORBIDDEN_PROPERTIES = new Set(['constructor', 'prototype', '__proto__']);

/** Every kind of syntax an equation uses. Anything else is not arithmetic. */
const ALLOWED_NODES = new Set([
  'Program', 'FunctionExpression', 'ExpressionStatement', 'BlockStatement', 'ReturnStatement',
  'EmptyStatement', 'VariableDeclaration', 'VariableDeclarator', 'ForStatement', 'WhileStatement',
  'DoWhileStatement', 'IfStatement', 'BreakStatement', 'AssignmentExpression', 'BinaryExpression',
  'LogicalExpression', 'UnaryExpression', 'UpdateExpression', 'ConditionalExpression',
  'SequenceExpression', 'CallExpression', 'MemberExpression', 'Identifier', 'Literal'
]);

/** Check one equation and return it as the source of a function. */
export function compileEquation(source, where) {
  const code = `(function (a) { ${source ?? ''}\nreturn a; })`;
  const fail = (why) => {
    throw new Error(`MilkDrop preset ${where}: ${why}`);
  };

  let tree;
  try {
    // As a module, because that is what it will be: strict mode throughout.
    tree = parse(code, { ecmaVersion: 2020, sourceType: 'module' });
  } catch (e) {
    fail(e.message);
  }
  // One statement holding one function, or the string closed ours and went on.
  const outer = tree.body[0]?.expression;
  if (tree.body.length !== 1 || outer?.type !== 'FunctionExpression') fail('not one function');

  const declared = new Set();
  const used = new Set();

  const visit = (node) => {
    if (!ALLOWED_NODES.has(node.type)) fail(`uses ${node.type}`);
    if (node.type === 'FunctionExpression' && node !== outer) fail('defines a function');
    if (node.type === 'Literal') {
      if (typeof node.value === 'string' && FORBIDDEN_PROPERTIES.has(node.value)) {
        fail(`reaches for ${node.value}`);
      }
      return;
    }
    if (node.type === 'Identifier') {
      used.add(node.name);
      return;
    }
    if (node.type === 'MemberExpression') {
      visit(node.object);
      if (node.computed) visit(node.property);
      else if (FORBIDDEN_PROPERTIES.has(node.property.name)) {
        fail(`reaches for ${node.property.name}`);
      }
      return;
    }
    if (node.type === 'VariableDeclarator') {
      if (node.id.type !== 'Identifier') fail('destructures');
      declared.add(node.id.name);
    }
    for (const value of Object.values(node)) {
      for (const child of Array.isArray(value) ? value : [value]) {
        if (child && typeof child.type === 'string') visit(child);
      }
    }
  };
  visit(outer);

  for (const name of used) {
    if (name !== 'a' && name !== 'Math' && !HELPERS.has(name) && !declared.has(name)) {
      fail(`names ${name}`);
    }
  }
  return code.slice(1, -1);
}

/** The source of a module whose default export is the preset, ready to load. */
export function compilePreset(preset, name) {
  // Mirrors what `Visualizer.loadPreset` builds from the strings, including
  // the empty string that stands for "no per-pixel (or per-point) equation".
  const optional = (source, where) => (source ? compileEquation(source, where) : "''");
  const part = (item, kind, i) => {
    const where = `${name}, ${kind} ${i}`;
    const fields = [`baseVals: ${JSON.stringify(item.baseVals)}`];
    if (item.baseVals.enabled) {
      fields.push(`init_eqs: ${compileEquation(item.init_eqs_str, where)}`);
      fields.push(`frame_eqs: ${compileEquation(item.frame_eqs_str, where)}`);
      if (kind === 'wave') fields.push(`point_eqs: ${optional(item.point_eqs_str, where)}`);
    }
    return `{ ${fields.join(', ')} }`;
  };

  return `export default {
  baseVals: ${JSON.stringify(preset.baseVals)},
  init_eqs: ${compileEquation(preset.init_eqs_str, name)},
  frame_eqs: ${compileEquation(preset.frame_eqs_str, name)},
  pixel_eqs: ${optional(preset.pixel_eqs_str, name)},
  shapes: [${preset.shapes.map((s, i) => part(s, 'shape', i)).join(', ')}],
  waves: [${preset.waves.map((w, i) => part(w, 'wave', i)).join(', ')}],
  warp: ${JSON.stringify(preset.warp)},
  comp: ${JSON.stringify(preset.comp)}
};
`;
}

const INDEX = 'virtual:milkdrop-presets';
const PRESET = 'virtual:milkdrop-preset/';

/** `virtual:milkdrop-presets` exports `loaders`, one lazy import per preset. */
export function milkdropPresets() {
  const root = resolve(import.meta.dirname, '..');
  const manifest = resolve(root, 'src/lib/visualizer/presets.json');
  const converted = resolve(root, 'node_modules/butterchurn-presets/presets/converted');
  const read = (path) => JSON.parse(readFileSync(path, 'utf8'));

  return {
    name: 'auvyrix-milkdrop-presets',
    resolveId(id) {
      if (id === INDEX || id.startsWith(PRESET)) return `\0${id}`;
    },
    load(id) {
      if (id === `\0${INDEX}`) {
        const lines = read(manifest).map(
          ({ id }) => `  ${JSON.stringify(id)}: () => import(${JSON.stringify(PRESET + id)})`
        );
        return `export const loaders = {\n${lines.join(',\n')}\n};\n`;
      }
      if (id.startsWith(`\0${PRESET}`)) {
        const wanted = id.slice(PRESET.length + 1);
        const entry = read(manifest).find((p) => p.id === wanted);
        if (!entry) throw new Error(`no MilkDrop preset called ${wanted}`);
        return compilePreset(read(resolve(converted, entry.file)), entry.file);
      }
    }
  };
}
