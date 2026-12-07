import { requireNativeModule } from "./native";

/** Browser-owned, cookie-less HTTP. IDs are increasing positive decimal u64 strings per session. */
export type HttpRequest = {
  url: string;
  method?: string;
  headers?: [string, string][];
  body?: string;
  bodyBase64?: string;
  binary?: boolean;
  anonymous?: boolean;
  redirects?: boolean;
  maxResponseBytes?: number;
};

export type HttpResponse = {
  status: number;
  url: string;
  headers: Record<string, string>;
  body?: string;
  bodyBase64?: string;
};

export type HttpHost = {
  request(id: string, spec: HttpRequest): Promise<HttpResponse>;
  cancel(id: string): Promise<void>;
};

export const requireHttpHost = (): HttpHost => requireNativeModule<HttpHost>("BayHttp");
