export function validHex(value: string) { return /^(?:[0-9a-fA-F]{2})(?:\s+[0-9a-fA-F]{2})*$/.test(value.trim()) }
