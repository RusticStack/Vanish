export type SnapShotWay = "window" | "desktop" | "none";

export interface SnapShotWindow {
  id: number;
  app: string;
  title: string;
}

export interface SnapShot {
  bytes: Uint8Array;
  window?: SnapShotWindow | null;
}

export const SnapShots = {
  way: async (): Promise<SnapShotWay> => "none",
  windows: async (): Promise<SnapShotWindow[]> => [],
  take: async (_id?: number | null): Promise<SnapShot | null> => null,
};
