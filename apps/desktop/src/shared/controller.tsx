import { compareDefault, compareShallow, configure, computed as memoize, observable, reaction, transaction } from 'mobx'
import { observer } from 'mobx-react-lite'
import { type ReactNode, type Ref, useId, useImperativeHandle, useLayoutEffect, useState } from 'react'
import { getLanguage, i18n, type TranslationKey, translate } from '@/shared/i18n'

configure({ enforceActions: 'never' })

type Cell<T> = { value: T }

export function state<T>(): Cell<T | undefined>
export function state<T>(value: T): Cell<T>
export function state<T>(value?: T): Cell<T | undefined> {
  return observable.object({ value })
}

export function shallowState<T>(): Cell<T | undefined>
export function shallowState<T>(value: T): Cell<T>
export function shallowState<T>(value?: T): Cell<T | undefined> {
  return observable.object({ value }, {}, { deep: false })
}

export function controlled<T>(read: () => T | undefined, change: (value: T) => void, initial: T): Cell<T> {
  const fallback = state(initial)
  return {
    get value() {
      const value = read()
      return value === undefined ? fallback.value : value
    },
    set value(value) {
      fallback.value = value
      change(value)
    },
  }
}

export function withPropDefaults<P extends object, D extends Partial<P>>(props: P, defaults: D) {
  type Result = Omit<P, keyof D> & D & { [K in keyof D & keyof P]-?: Exclude<P[K], undefined> }
  return new Proxy(props, {
    get(target, key) {
      return target[key as keyof P] ?? defaults[key as keyof P]
    },
  }) as Result
}

export function elementRef<T>(initial: T): Cell<T> & { attach: (element: NonNullable<T> | null) => void } {
  const target = shallowState(initial)
  return Object.assign(target, {
    attach(element: NonNullable<T> | null) {
      target.value = element ?? initial
    },
  })
}

export function derived<T>(source: (() => T) | { get: () => T; set: (value: T) => void }): Cell<T> {
  const result = memoize(typeof source === 'function' ? source : source.get)
  return {
    get value() {
      return result.get()
    },
    set value(value) {
      if (typeof source === 'object') source.set(value)
    },
  }
}

type Source<T> = Cell<T> | (() => T)
type SourceValue<S> = S extends Source<infer T> ? T : never
type Sources<T extends readonly Source<unknown>[]> = { [K in keyof T]: SourceValue<T[K]> }
type WatchOptions = { immediate?: boolean; deep?: boolean; flush?: 'sync' | 'pre' | 'post' }
type Cleanup = (callback: () => void) => void

function read<T>(source: Source<T>): T {
  return typeof source === 'function' ? source() : source.value
}

function observeNested(value: unknown, seen = new Set<object>()) {
  if (typeof value !== 'object' || value === null || seen.has(value)) return
  seen.add(value)
  if (Array.isArray(value) || value instanceof Map || value instanceof Set) {
    for (const item of value.values()) observeNested(item, seen)
  } else if (Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null) {
    for (const item of Object.values(value)) observeNested(item, seen)
  }
}

const language = shallowState(getLanguage())
i18n.on('languageChanged', () => {
  language.value = getLanguage()
})

export function desktopStrings() {
  const t = (
    key: string,
    values?: Readonly<Record<string, unknown>> | number,
    options?: { locale?: ReturnType<typeof getLanguage> },
  ) => translate(key as TranslationKey, values, options?.locale ?? language.value)
  const te = (key: string) => i18n.exists(key, { lng: language.value })
  return { t, te, locale: language }
}

export function afterRender() {
  return new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
}

export class ComponentScope {
  constructor(readonly id: string) {}

  private starts: (() => void)[] = []
  private stops: (() => void)[] = []
  private listeners: (() => () => void)[] = []
  private handle = {}

  expose(handle: object) {
    this.handle = handle
  }

  getHandle = () => this.handle

  mount = (callback: () => void) => {
    this.starts.push(callback)
  }

  dispose = (callback: () => void) => {
    this.stops.push(callback)
  }

  watch<T>(source: Source<T>, update: (value: T, previous: T, cleanup: Cleanup) => void, options?: WatchOptions): void
  watch<T extends readonly Source<unknown>[]>(
    source: [...T],
    update: (value: Sources<T>, previous: Sources<T>, cleanup: Cleanup) => void,
    options?: WatchOptions,
  ): void
  watch(
    source: Source<unknown> | Source<unknown>[],
    update: (value: never, previous: never, cleanup: Cleanup) => void,
    options?: WatchOptions,
  ) {
    const readValue = () => (Array.isArray(source) ? source.map(read) : read(source))
    this.listeners.push(() => {
      let cleanup: (() => void) | undefined
      const stop = reaction(
        () => {
          const value = readValue()
          if (options?.deep) observeNested(value)
          return value
        },
        (value, previous) => {
          cleanup?.()
          cleanup = undefined
          update(value as never, previous as never, (callback) => {
            cleanup = callback
          })
        },
        {
          fireImmediately: options?.immediate,
          equals: options?.deep ? () => false : Array.isArray(source) ? compareShallow : compareDefault,
          scheduler: options?.flush === 'sync' ? undefined : queueMicrotask,
        },
      )
      return () => {
        stop()
        cleanup?.()
      }
    })
  }

  connect = () => {
    const unlisten = this.listeners.map((listen) => listen())
    for (const start of this.starts) start()
    return () => {
      for (const stop of unlisten) stop()
      for (const stop of this.stops) stop()
    }
  }
}

export function component<P extends object>(create: (scope: ComponentScope, props: P) => () => ReactNode) {
  const View = observer(function ControllerView({ render }: { render: () => ReactNode }) {
    return render()
  })
  return function Component(props: P) {
    const id = useId()
    const [controller] = useState(() => {
      const scope = new ComponentScope(id)
      const input = observable.object({ ...props }, {}, { deep: false })
      return { input, render: create(scope, input), scope }
    })
    useLayoutEffect(() => {
      transaction(() => {
        for (const key of Object.keys(controller.input)) {
          if (!Object.hasOwn(props, key)) delete controller.input[key as keyof P]
        }
        Object.assign(controller.input, props)
      })
    }, [controller, props])
    useLayoutEffect(controller.scope.connect, [controller])
    useImperativeHandle('ref' in props ? (props.ref as Ref<object>) : undefined, controller.scope.getHandle, [
      controller,
    ])
    return <View render={controller.render} />
  }
}
