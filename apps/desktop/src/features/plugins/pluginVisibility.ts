/** Bounded FormRender show / v-show predicates: keys, !, &&, ||, and parentheses. */

const MAX_LENGTH = 256
const MAX_TOKENS = 64
const KEY = /^[A-Za-z0-9_-]+$/

type Token = { kind: 'key'; value: string } | { kind: 'and' | 'or' | 'not' | 'lparen' | 'rparen' }

type Expr =
  | { kind: 'key'; value: string }
  | { kind: 'not'; value: Expr }
  | { kind: 'and' | 'or'; left: Expr; right: Expr }

function tokenize(input: string): Token[] | null {
  if (!input || input.length > MAX_LENGTH) return null
  const tokens: Token[] = []
  let index = 0
  while (index < input.length) {
    const char = input[index]
    if (char === ' ' || char === '\t' || char === '\n' || char === '\r') {
      index += 1
      continue
    }
    if (char === '(') {
      tokens.push({ kind: 'lparen' })
      index += 1
    } else if (char === ')') {
      tokens.push({ kind: 'rparen' })
      index += 1
    } else if (char === '!') {
      tokens.push({ kind: 'not' })
      index += 1
    } else if (char === '&' && input[index + 1] === '&') {
      tokens.push({ kind: 'and' })
      index += 2
    } else if (char === '|' && input[index + 1] === '|') {
      tokens.push({ kind: 'or' })
      index += 2
    } else if (/[A-Za-z0-9_-]/.test(char)) {
      const start = index
      index += 1
      while (index < input.length && /[A-Za-z0-9_-]/.test(input[index])) index += 1
      const value = input.slice(start, index)
      if (!KEY.test(value)) return null
      tokens.push({ kind: 'key', value })
    } else {
      return null
    }
    if (tokens.length > MAX_TOKENS) return null
  }
  return tokens.length > 0 ? tokens : null
}

function parse(tokens: Token[]): Expr | null {
  let index = 0
  const peek = () => tokens[index]
  const bump = () => tokens[index++]
  const parseOr = (): Expr | null => {
    let left = parseAnd()
    if (!left) return null
    while (peek()?.kind === 'or') {
      bump()
      const right = parseAnd()
      if (!right) return null
      left = { kind: 'or', left, right }
    }
    return left
  }
  const parseAnd = (): Expr | null => {
    let left = parseUnary()
    if (!left) return null
    while (peek()?.kind === 'and') {
      bump()
      const right = parseUnary()
      if (!right) return null
      left = { kind: 'and', left, right }
    }
    return left
  }
  const parseUnary = (): Expr | null => {
    if (peek()?.kind === 'not') {
      bump()
      const value = parseUnary()
      return value ? { kind: 'not', value } : null
    }
    return parsePrimary()
  }
  const parsePrimary = (): Expr | null => {
    const token = bump()
    if (!token) return null
    if (token.kind === 'key') return { kind: 'key', value: token.value }
    if (token.kind === 'lparen') {
      const expr = parseOr()
      if (!expr || bump()?.kind !== 'rparen') return null
      return expr
    }
    return null
  }
  const expr = parseOr()
  return expr && index === tokens.length ? expr : null
}

function evaluate(expr: Expr, model: Record<string, unknown>): boolean {
  switch (expr.kind) {
    case 'key':
      return Boolean(model[expr.value])
    case 'not':
      return !evaluate(expr.value, model)
    case 'and':
      return evaluate(expr.left, model) && evaluate(expr.right, model)
    case 'or':
      return evaluate(expr.left, model) || evaluate(expr.right, model)
  }
}

/** Returns true when there is no binding or the predicate cannot be parsed (engine reports unsupported). */
export function pluginElementVisible(expression: unknown, model: Record<string, unknown>): boolean {
  if (typeof expression !== 'string' || expression.length === 0) return true
  const tokens = tokenize(expression)
  if (!tokens) return true
  const expr = parse(tokens)
  if (!expr) return true
  return evaluate(expr, model)
}
