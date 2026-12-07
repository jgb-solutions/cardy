/**
 * Minimal Connect client for Speed, used by the end-to-end tests only.
 * Apps generate their own client from the same protos.
 */
import {
  type Client,
  createClient,
  type Interceptor,
  type Transport,
} from "@connectrpc/connect";
import { createGrpcWebTransport } from "@connectrpc/connect-web";
import { SocialCardService } from "./gen/speed/socialcards/v1/social_cards_pb.js";
import { StreamFramesService } from "./gen/speed/streamframes/v1/streamframes_pb.js";

export * from "./gen/speed/socialcards/v1/social_cards_pb.js";
export * from "./gen/speed/streamframes/v1/streamframes_pb.js";
export { Code, ConnectError } from "@connectrpc/connect";

export interface SpeedOptions {
  /** SPEED_URL */
  baseUrl: string;
  /** SPEED_TOKEN */
  token: string;
  timeoutMs?: number;
}

function transport(options: SpeedOptions): Transport {
  const authorization = `Bearer ${options.token}`;
  const auth: Interceptor = (next) => (req) => {
    req.header.set("authorization", authorization);
    return next(req);
  };
  return createGrpcWebTransport({
    baseUrl: options.baseUrl,
    interceptors: [auth],
    defaultTimeoutMs: options.timeoutMs ?? 8000,
  });
}

export function createSocialCardsClient(
  options: SpeedOptions,
): Client<typeof SocialCardService> {
  return createClient(SocialCardService, transport(options));
}

export function createStreamFramesClient(
  options: SpeedOptions,
): Client<typeof StreamFramesService> {
  return createClient(
    StreamFramesService,
    transport({ timeoutMs: 30_000, ...options }),
  );
}
