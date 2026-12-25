import type { AppSettings } from '../../src/data/model/AppSettings';
import type { CloudFileEntry } from '../../src/data/model/CloudFileEntry';
import type { OpenCodeModelsResponse } from '../../src/data/model/OpenCodeModelsResponse';
import type { OpenCodeUsageResponse } from '../../src/data/model/OpenCodeUsageResponse';
import type { UpdateSettingsRequest } from '../../src/data/model/UpdateSettingsRequest';
import { Deferred } from './Deferred';
import { FakeSettingsRepository } from './FakeSettingsRepository';

/** The slow requests of Settings wait until the test answers them. The others answer at once. */
export class SlowSettingsRepository extends FakeSettingsRepository {
  models: Deferred<OpenCodeModelsResponse>[] = [];
  usages: Deferred<OpenCodeUsageResponse>[] = [];
  files: Deferred<CloudFileEntry[]>[] = [];
  updates: { request: UpdateSettingsRequest; answer: Deferred<void> }[] = [];
  disconnects: Deferred<void>[] = [];

  private add<T>(list: Deferred<T>[]): Promise<T> {
    const answer = new Deferred<T>();
    list.push(answer);
    return answer.promise;
  }

  async listOpenCodeModels(): Promise<OpenCodeModelsResponse> {
    return this.add(this.models);
  }

  async getOpenCodeUsage(): Promise<OpenCodeUsageResponse> {
    return this.add(this.usages);
  }

  async listCloudFiles(): Promise<CloudFileEntry[]> {
    return this.add(this.files);
  }

  async updateSettings(request: UpdateSettingsRequest): Promise<AppSettings> {
    const answer = new Deferred<void>();
    this.updates.push({ request, answer });
    await answer.promise;
    return super.updateSettings(request);
  }

  async disconnectCloud(): Promise<AppSettings> {
    await this.add(this.disconnects);
    return super.disconnectCloud();
  }

  /** Usage data that can be told apart by its quota. */
  async usage(remaining: number): Promise<OpenCodeUsageResponse> {
    const usage = await super.getOpenCodeUsage();
    return { ...usage, rolling_5h: { ...usage.rolling_5h!, remaining_percent: remaining } };
  }
}
