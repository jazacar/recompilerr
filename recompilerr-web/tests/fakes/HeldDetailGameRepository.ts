import type { Game } from '../../src/data/model/Game';
import { Deferred } from './Deferred';
import { FakeGameRepository } from './FakeGameRepository';

/** After `holdDetail`, the next `getGame` waits until the test releases it. */
export class HeldDetailGameRepository extends FakeGameRepository {
  private held: Deferred<void> | null = null;
  detailRequests = 0;

  holdDetail(): Deferred<void> {
    this.held = new Deferred<void>();
    return this.held;
  }

  async getGame(id: string): Promise<Game> {
    this.detailRequests += 1;
    const held = this.held;
    this.held = null;
    await held?.promise;
    return super.getGame(id);
  }
}
