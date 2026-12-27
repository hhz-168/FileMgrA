export interface PhoneFetchError {
  code: string;
  message: string;
}

export async function phoneFetchJson<T>(
  base: string,
  path: string,
  timeoutMs = 15000,
  fetchImpl: typeof fetch = fetch
): Promise<T> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetchImpl(`${base}${path}`, { signal: controller.signal });
    if (!res.ok) {
      let code = "PHONE_SHARE_HTTP";
      let message = `HTTP ${res.status}`;
      try {
        const data = (await res.json()) as { code?: string; message?: string };
        if (data.code) code = data.code;
        if (data.message) message = data.message;
      } catch {
        // keep defaults
      }
      throw { code, message } satisfies PhoneFetchError;
    }
    return (await res.json()) as T;
  } catch (err) {
    if (controller.signal.aborted) {
      throw {
        code: "PHONE_SHARE_TIMEOUT",
        message: "phone share request timed out",
      } satisfies PhoneFetchError;
    }
    throw err;
  } finally {
    clearTimeout(timer);
  }
}
