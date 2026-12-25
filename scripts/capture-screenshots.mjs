import { copyFile, mkdir, mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

if (process.platform !== 'win32') {
  console.error('Screenshot capture requires Windows and the WebView2 runtime.')
  process.exit(1)
}

const root = resolve(import.meta.dirname, '..')
const renderer = 'target/screenshots-ui'
const outputDir = join(root, 'assets', 'images', 'docs')
const filenames = ['lancube-main.png', 'lancube-settings.png']
const pngSignature = Buffer.from('89504e470d0a1a0a', 'hex')
const config = {
  identifier: 'io.github.pbxx.mcprism.screenshots',
  build: { devUrl: null, frontendDist: `../${renderer}` },
  app: {
    security: {
      capabilities: [{
        identifier: 'screenshots',
        windows: ['main'],
        permissions: ['allow-capture-screenshot', 'allow-finish-screenshots'],
      }],
    },
  },
}

async function run(command, env = process.env) {
  const child = Bun.spawn(command, { cwd: root, env, stdout: 'inherit', stderr: 'inherit' })
  const code = await child.exited
  if (code !== 0) throw new Error(`${command[0]} exited with code ${code}`)
}

const stagingDir = await mkdtemp(join(tmpdir(), 'lancube-screenshots-'))
try {
  await run([process.execPath, 'run', 'vite', 'build', '--mode', 'screenshots', '--outDir', renderer])
  await run(['cargo', 'run', '--locked', '-p', 'lancube', '--features', 'custom-protocol,screenshots'], {
    ...process.env,
    TAURI_CONFIG: JSON.stringify(config),
    LANCUBE_SCREENSHOT_OUTPUT: stagingDir,
  })

  for (const filename of filenames) {
    const image = await readFile(join(stagingDir, filename))
    if (!image.subarray(0, pngSignature.length).equals(pngSignature)) {
      throw new Error(`WebView2 did not produce a PNG for ${filename}`)
    }
  }
  await mkdir(outputDir, { recursive: true })
  for (const filename of filenames) {
    await copyFile(join(stagingDir, filename), join(outputDir, filename))
  }
  console.log(`Screenshots saved in ${outputDir}`)
} finally {
  await rm(stagingDir, { recursive: true, force: true })
}
