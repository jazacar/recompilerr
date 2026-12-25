import type { Game } from '../../src/data/model/Game';
import type { RecompileRequest } from '../../src/data/model/RecompileRequest';
import { FakeGameRepository } from './FakeGameRepository';

/** The requests of the actions wait until the test releases them, all in order of arrival. */
export class SlowGameRepository extends FakeGameRepository {
  calls: string[] = [];
  private waiting: (() => void)[] = [];

  private hold(call: string): Promise<void> {
    this.calls.push(call);
    return new Promise((resolve) => this.waiting.push(resolve));
  }

  releaseNext(): void {
    this.waiting.shift()?.();
  }

  async searchGame(id: string): Promise<Game> {
    await this.hold(`search:${id}`);
    return super.searchGame(id);
  }

  async recompileGame(id: string, request?: RecompileRequest): Promise<Game> {
    await this.hold(`recompile:${id}`);
    return super.recompileGame(id, request);
  }
}
