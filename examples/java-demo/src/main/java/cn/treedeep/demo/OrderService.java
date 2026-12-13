package cn.treedeep.demo;

/** 从调用方阅读接口，再切换到具体实现。 */
@Audited
public final class OrderService extends BaseService {
    private final OrderRepository repository;

    public OrderService(OrderRepository repository) { this.repository = repository; }

    public Order create(String id) { return create(id, 0); }

    public Order create(String id, int amount) {
        requireId(id);
        Order order = new Order(id, amount, OrderStatus.CREATED);
        repository.save(order);
        return order;
    }
}
