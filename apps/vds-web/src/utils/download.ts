/** Saves text or a blob as a file through the browser. */
export function downloadFile(content: string | Blob, filename: string, mimeType = 'application/json') {
  const blob = typeof content === 'string' ? new Blob([content], { type: mimeType }) : content
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  document.body.append(link)
  link.click()
  link.remove()
  URL.revokeObjectURL(url)
}

/** A file name made from a user-chosen document name. */
export function jsonFileName(name: string) {
  return `${name.replace(/[^a-z0-9_-]+/gi, '-').toLowerCase()}.json`
}
