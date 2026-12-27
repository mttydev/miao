import { describe, expect, test } from "bun:test"
import { readdirSync, readFileSync } from "node:fs"
import { join } from "node:path"
import ts from "typescript"

type DeclInfo = { index: number; line: number; fnBody?: ts.Node }

function collectBindingNames(name: ts.BindingName, cb: (n: string) => void) {
  if (ts.isIdentifier(name)) {
    cb(name.text)
    return
  }
  if (ts.isArrayBindingPattern(name) || ts.isObjectBindingPattern(name)) {
    for (const el of name.elements) {
      if (ts.isBindingElement(el)) collectBindingNames(el.name, cb)
    }
  }
}

function findTdzViolations(sourceFile: ts.SourceFile, fileName: string): string[] {
  const violations: string[] = []

  const checkIdent = (
    node: ts.Identifier,
    stmtIdx: number,
    declIndex: Map<string, DeclInfo>,
    shadowed: Set<string>,
  ) => {
    const name = node.text
    if (shadowed.has(name)) return
    const decl = declIndex.get(name)
    if (!decl || decl.index <= stmtIdx) return
    const useLine = sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile)).line + 1
    violations.push(`${fileName}:${useLine} synchronously references '${name}' declared later at line ${decl.line}`)
  }

  const visitSync = (
    node: ts.Node,
    stmtIdx: number,
    declIndex: Map<string, DeclInfo>,
    shadowed: Set<string>,
    visitedFns: Set<string>,
  ) => {
    if (ts.isFunctionDeclaration(node) || ts.isFunctionExpression(node) || ts.isArrowFunction(node)) return
    if (ts.isTypeNode(node) || ts.isTypeAliasDeclaration(node) || ts.isInterfaceDeclaration(node)) return

    if (ts.isBlock(node)) {
      const innerShadowed = new Set(shadowed)
      for (const s of node.statements) {
        if (!ts.isVariableStatement(s)) continue
        for (const d of s.declarationList.declarations) collectBindingNames(d.name, (n) => innerShadowed.add(n))
      }
      for (const s of node.statements) visitSync(s, stmtIdx, declIndex, innerShadowed, visitedFns)
      return
    }

    if (ts.isCallExpression(node)) {
      visitSync(node.expression, stmtIdx, declIndex, shadowed, visitedFns)
      const calleeText = node.expression.getText(sourceFile)
      if (ts.isIdentifier(node.expression) && !shadowed.has(calleeText) && !visitedFns.has(calleeText)) {
        const target = declIndex.get(calleeText)
        if (target?.fnBody) {
          const nextVisited = new Set(visitedFns)
          nextVisited.add(calleeText)
          visitSync(target.fnBody, stmtIdx, declIndex, shadowed, nextVisited)
        }
      }
      const syncCallbackCallee =
        calleeText === "createMemo" ||
        calleeText === "untrack" ||
        calleeText === "batch" ||
        calleeText === "createRoot" ||
        calleeText.endsWith(".map") ||
        calleeText.endsWith(".filter") ||
        calleeText.endsWith(".find") ||
        calleeText.endsWith(".some") ||
        calleeText.endsWith(".every") ||
        calleeText.endsWith(".reduce") ||
        calleeText.endsWith(".flatMap") ||
        calleeText.endsWith(".forEach")
      for (const arg of node.arguments) {
        if (syncCallbackCallee && (ts.isArrowFunction(arg) || ts.isFunctionExpression(arg))) {
          const innerShadowed = new Set(shadowed)
          for (const p of arg.parameters) collectBindingNames(p.name, (n) => innerShadowed.add(n))
          visitSync(arg.body, stmtIdx, declIndex, innerShadowed, visitedFns)
          continue
        }
        visitSync(arg, stmtIdx, declIndex, shadowed, visitedFns)
      }
      return
    }

    if (ts.isPropertyAccessExpression(node)) {
      visitSync(node.expression, stmtIdx, declIndex, shadowed, visitedFns)
      return
    }
    if (ts.isPropertyAssignment(node)) {
      visitSync(node.initializer, stmtIdx, declIndex, shadowed, visitedFns)
      return
    }
    if (ts.isShorthandPropertyAssignment(node)) {
      checkIdent(node.name, stmtIdx, declIndex, shadowed)
      return
    }
    if (ts.isJsxAttribute(node)) {
      if (node.initializer) visitSync(node.initializer, stmtIdx, declIndex, shadowed, visitedFns)
      return
    }
    if (ts.isVariableDeclaration(node)) {
      if (node.initializer) visitSync(node.initializer, stmtIdx, declIndex, shadowed, visitedFns)
      return
    }
    if (ts.isIdentifier(node)) {
      checkIdent(node, stmtIdx, declIndex, shadowed)
      return
    }
    ts.forEachChild(node, (child) => visitSync(child, stmtIdx, declIndex, shadowed, visitedFns))
  }

  const checkBlock = (block: ts.Block | ts.SourceFile) => {
    const declIndex = new Map<string, DeclInfo>()
    const stmts = block.statements
    for (let i = 0; i < stmts.length; i++) {
      const st = stmts[i]
      if (ts.isVariableStatement(st)) {
        const flags = st.declarationList.flags
        const isLexical = (flags & ts.NodeFlags.Const) !== 0 || (flags & ts.NodeFlags.Let) !== 0
        if (!isLexical) continue
        const line = sourceFile.getLineAndCharacterOfPosition(st.getStart(sourceFile)).line + 1
        for (const decl of st.declarationList.declarations) {
          const fnBody =
            decl.initializer && (ts.isArrowFunction(decl.initializer) || ts.isFunctionExpression(decl.initializer))
              ? decl.initializer.body
              : undefined
          collectBindingNames(decl.name, (name) => declIndex.set(name, { index: i, line, fnBody }))
        }
        continue
      }
      if (ts.isFunctionDeclaration(st) && st.name && st.body) {
        const line = sourceFile.getLineAndCharacterOfPosition(st.getStart(sourceFile)).line + 1
        declIndex.set(st.name.text, { index: -1, line, fnBody: st.body })
      }
    }

    for (let i = 0; i < stmts.length; i++) {
      visitSync(stmts[i], i, declIndex, new Set(), new Set())
    }
    for (const st of stmts) recurseBlocks(st)
  }

  const recurseBlocks = (node: ts.Node) => {
    if (ts.isBlock(node)) {
      checkBlock(node)
      return
    }
    ts.forEachChild(node, recurseBlocks)
  }

  checkBlock(sourceFile)
  return violations
}

describe("desktop SolidJS synchronous declaration order", () => {
  test("no createMemo or synchronous component setup references a later const/let binding (TDZ guard)", () => {
    const srcDir = import.meta.dir
    const files = readdirSync(srcDir).filter((f) => (f.endsWith(".ts") || f.endsWith(".tsx")) && !f.endsWith(".test.ts"))
    const allViolations: string[] = []
    for (const file of files) {
      const fullPath = join(srcDir, file)
      const content = readFileSync(fullPath, "utf8")
      const sf = ts.createSourceFile(
        fullPath,
        content,
        ts.ScriptTarget.Latest,
        true,
        file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
      )
      allViolations.push(...findTdzViolations(sf, file))
    }
    expect(allViolations).toEqual([])
  })
})
