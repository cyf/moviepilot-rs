import { expect, test } from '@playwright/test'
import type { Webhook, WebhookConfig, Workflow } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

type WebhookFixture = {
  workflow: Workflow
  hook: Webhook | null
  saves: { config: WebhookConfig; token: string | null }[]
  conflict: boolean
}
declare global {
  interface Window {
    webhookFixture: WebhookFixture
  }
}

function initialize(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state: WebhookFixture = {
    workflow: {
      id: 'incoming',
      name: 'Incoming events',
      enabled: true,
      revision: 1,
      steps: [],
      trigger: { kind: 'manual' },
      edges: [],
      nodes: [
        {
          id: 'note',
          name: 'Handle event',
          action: { kind: 'notify', message: 'Event' },
          join: 'all',
          max_attempts: 1,
          retry_delay_seconds: 0,
          when: '',
          inputs: { message: 'webhook.message' },
        },
      ],
    },
    hook: null,
    saves: [],
    conflict: false,
  }
  window.webhookFixture = state
  const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (name: string, payload: CommandPayload) => {
        if (name === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (name === 'plugin:event|listen') return 1
        if (name === 'plugin:event|unlisten') return
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return { language, theme: language === 'en' ? 'light' : 'dark', path_mappings: [], hue: 220 }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'workflows':
            return clone([state.workflow])
          case 'workflow_runtime':
            return []
          case 'workflow_runs':
            return { items: [], page: 1, pages: 0, total: 0 }
          case 'save_workflow':
            state.workflow = clone({ ...args.workflow, revision: args.workflow.revision + 1 })
            return clone(state.workflow)
          case 'webhooks':
            return state.hook ? clone([state.hook]) : []
          case 'save_webhook': {
            if (state.conflict) throw { code: 'webhook_changed', message: 'Raw stale config error' }
            state.saves.push(clone({ config: args.config, token: args.token ?? null }))
            state.hook = {
              config: { ...args.config, revision: `revision-${state.saves.length}` },
              token_saved: true,
              endpoint: `http://127.0.0.1:16123/webhooks/${args.config.id}`,
            }
            return clone(state.hook)
          }
          case 'rotate_webhook_token': {
            if (!state.hook) throw new Error('No webhook')
            state.hook.config.revision = 'rotated'
            return { webhook: clone(state.hook), token: 'new-token-only-shown-once-12345' }
          }
          case 'delete_webhook':
            state.hook = null
            return null
          case 'webhook_receipts':
            return {
              items: state.hook
                ? [
                    {
                      id: 'receipt',
                      webhook_id: args.id,
                      workflow_id: 'incoming',
                      request_id: 'external-42',
                      event: {
                        sequence: 1,
                        kind: 'webhook_received',
                        subject_id: args.id,
                        title: 'Incoming events',
                        created_at: '2026-10-28T00:00:00Z',
                      },
                      payload: { message: 'External event' },
                      received_at: '2026-10-28T00:00:00Z',
                    },
                  ]
                : [],
              page: 1,
              pages: state.hook ? 1 : 0,
              total: state.hook ? 1 : 0,
            }
          default:
            return []
        }
      },
    },
  })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`workflow webhook setup, token rotation, receipts and disabling in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initialize, language)
    await page.goto('/')
    await navigate(page, c.workflows)
    await page.getByRole('button', { name: c.workflowEdit, exact: true }).click()
    const dialog = page.locator('dialog.workflow-dialog').first()
    await dialog.getByRole('combobox', { name: c.workflowTrigger, exact: true }).selectOption('webhook')
    await expect(dialog.getByText(c.workflowWebhookHint, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.workflowSave, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.webhookFixture.workflow.trigger.kind)).toBe('webhook')
    const panel = page.locator('.workflow-webhooks')
    await panel.locator(':scope > summary').click()
    const token = panel.getByLabel(c.webhookToken, { exact: true })
    await panel.getByRole('button', { name: c.webhookGenerate, exact: true }).click()
    await expect(token).toHaveValue(/^[0-9a-f]{64}$/)
    await expect(token).toHaveAttribute('type', 'text')
    await panel.getByRole('button', { name: c.webhookHide, exact: true }).click()
    await expect(token).toHaveAttribute('type', 'password')
    await panel.getByRole('button', { name: c.webhookSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.webhookSaved)
    await expect(panel.getByLabel(c.webhookEndpoint, { exact: true })).toHaveValue(
      /^http:\/\/127\.0\.0\.1:16123\/webhooks\//,
    )
    await panel.getByRole('button', { name: c.webhookRefresh, exact: true }).click()
    await expect(token).toHaveValue('')
    await expect(token).toHaveAttribute('placeholder', '••••••••')
    await expect(panel.getByText(c.webhookReceiptId.replace('{id}', 'external-42'), { exact: true })).toBeVisible()
    await panel.getByText(c.webhookPayload, { exact: true }).click()
    await expect(panel.locator('pre')).toContainText('External event')
    await panel.screenshot({ path: `test-results/ui/workflow-webhooks-${language}.png`, animations: 'disabled' })
    page.once('dialog', (dialog) => dialog.accept())
    await panel.getByRole('button', { name: c.webhookRotate, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.webhookRotated)
    await expect(token).toHaveValue('new-token-only-shown-once-12345')
    await panel.locator(':scope > summary').click()
    await panel.locator(':scope > summary').click()
    await expect(token).toHaveValue('')
    await panel.getByRole('checkbox', { name: c.webhookEnabled, exact: true }).uncheck()
    await panel.getByRole('button', { name: c.webhookSave, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.webhookFixture.saves.at(-1)?.config.enabled)).toBe(false)
    expect(await page.evaluate(() => window.webhookFixture.saves.at(-1)?.token)).toBeNull()
    page.once('dialog', (dialog) => dialog.accept())
    await panel.getByRole('button', { name: c.webhookDelete, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.webhookRemoved)
    await expect(panel.getByRole('button', { name: c.webhookDelete, exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test(`webhook stale saves keep the local draft and show a localized error in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript(initialize, language)
    await page.addInitScript(() => {
      window.webhookFixture.workflow.trigger = { kind: 'webhook', webhook_id: 'c240067e-1b42-4c01-a205-313962966342' }
      window.webhookFixture.hook = {
        config: {
          id: 'c240067e-1b42-4c01-a205-313962966342',
          workflow_id: 'incoming',
          name: 'Saved endpoint',
          enabled: true,
          revision: 'one',
        },
        token_saved: true,
        endpoint: 'http://127.0.0.1:16123/webhooks/c240067e-1b42-4c01-a205-313962966342',
      }
      window.webhookFixture.conflict = true
    })
    await page.goto('/')
    await navigate(page, c.workflows)
    const panel = page.locator('.workflow-webhooks')
    await panel.locator(':scope > summary').click()
    const name = panel.getByLabel(c.webhookName, { exact: true })
    await name.fill('Draft endpoint')
    await panel.getByRole('button', { name: c.webhookSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.webhookChanged)
    await expect(name).toHaveValue('Draft endpoint')
    expect(await page.evaluate(() => window.webhookFixture.hook?.config.name)).toBe('Saved endpoint')
  })
}
