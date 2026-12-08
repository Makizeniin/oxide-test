# PACK.zip: подтверждённые наблюдения
- bear_ai, boar_ai, deer_ai: префабы подтверждены, сетевые компоненты AIEventHandler, AISettings, AIBrain, AnimalVitals, EntityDeathHandler, MineableAnimal; NetworkTransform в манифесте отсутствует.
- AIBrain: RpcAnimToggleBool(string,bool), RpcAnimSetTrigger(string), RpcScreamAI(bool). Дамп деклараций не содержит реализации, координатный RPC не найден. Нельзя считать существующий SpawnMessage обновлением позиции.
- LuckyWheel: SyncVar syncAngle; LuckyWheelTerminal: RpcSetNextSpinTime, RpcWinSound, RpcSetLocked; Seat наследует InteractableObject. В архиве нет подтверждённого соответствия sceneId и порядка компонентов сетевых экземпляров. Нативное колесо и кресла не включены. Не добавлены ставки или выдача случайных призов за ставки.
